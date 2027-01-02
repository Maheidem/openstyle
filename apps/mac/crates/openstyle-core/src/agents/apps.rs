//! Adds this app to the AI apps of the person: Claude Code, pi and Codex (`agent-install.ts`). It runs the command of
//! each app and never writes a file of it. It reads the files of pi and Claude Code, to see and to keep what is there. Nothing runs before a screen asks.
use crate::{Core, CoreError, OpenstyleCore, meetings::run};
use openstyle_model::{AgentApp, AgentAppRow, AgentAppState, AgentProgram};
use serde_json::{Value, json};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{process::Command, sync::OnceCell};

const APPS: [AgentApp; 3] = [AgentApp::Claude, AgentApp::Pi, AgentApp::Codex];
/// The files of a shell can wait for something.
const SHELL: Duration = Duration::from_secs(5);
const COMMAND: Duration = Duration::from_secs(20);
/// The shell of the person can print other things first.
const MARK: &str = "__OPENSTYLE_PATH__=";

fn name(app: AgentApp) -> &'static str {
    match app {
        AgentApp::Claude => "claude",
        AgentApp::Pi => "pi",
        AgentApp::Codex => "codex",
    }
}

fn claude_entry(own: &AgentProgram) -> String {
    json!({ "type": "stdio", "command": own.program, "args": own.args }).to_string()
}

fn add_args(app: AgentApp, own: &AgentProgram) -> Vec<String> {
    let text = |all: &[&str]| all.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
    if app == AgentApp::Claude {
        let entry = claude_entry(own);
        return text(&["mcp", "add-json", "-s", "user", &own.name, &entry]);
    }
    let mut all = text(&["mcp", "add", &own.name, "--", &own.program]);
    all.extend(own.args.clone());
    all
}

fn remove_args(app: AgentApp, own: &AgentProgram) -> Vec<&str> {
    match app {
        AgentApp::Claude => vec!["mcp", "remove", "-s", "user", &own.name],
        _ => vec!["mcp", "remove", &own.name],
    }
}

/// The path can hold a space.
fn quoted(word: &str) -> String {
    let mut out = String::from('"');
    for c in word.chars() {
        if ['"', '\\', '$', '`'].contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
    out + "\""
}

/// For Terminal.
fn add_command(app: AgentApp, own: &AgentProgram) -> String {
    if app == AgentApp::Claude {
        let entry = claude_entry(own).replace('\'', "'\\''");
        return format!("claude mcp add-json -s user {} '{entry}'", own.name);
    }
    let words = std::iter::once(&own.program).chain(&own.args);
    let words: Vec<String> = words.map(|w| quoted(w)).collect();
    format!("{} mcp add {} -- {}", name(app), own.name, words.join(" "))
}

fn remove_command(app: AgentApp, own: &AgentProgram) -> String {
    format!("{} {}", name(app), remove_args(app, own).join(" "))
}

/// Where Claude Code keeps the entries of the person.
fn claude_file(own: &AgentProgram) -> PathBuf {
    let folder = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|f| !f.is_empty());
    let folder = own
        .claude
        .clone()
        .map(PathBuf::from)
        .or(folder.map(Into::into));
    folder.unwrap_or_else(home).join(".claude.json")
}

/// What an app has under our name.
fn entry(command: Option<&Value>, own: &AgentProgram) -> AgentAppState {
    match command.and_then(Value::as_str) == Some(&own.program) {
        true => AgentAppState::Added,
        false => AgentAppState::Other,
    }
}

/// `out`: what `claude mcp get` or `codex mcp get --json` printed. `None`: it has no such entry.
fn parse_get(app: AgentApp, out: Option<&str>, own: &AgentProgram) -> AgentAppState {
    let Some(out) = out else {
        return AgentAppState::NotAdded;
    };
    if app == AgentApp::Claude {
        let line = format!("Command: {}", own.program);
        return match out.lines().any(|l| l.trim() == line) {
            true => AgentAppState::Added,
            false => AgentAppState::Other,
        };
    }
    let out: Value = serde_json::from_str(out).unwrap_or_default();
    entry(out["transport"].get("command"), own)
}

fn parse_pi(text: Option<&str>, own: &AgentProgram) -> AgentAppState {
    let all: Value = text
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default();
    match all["mcpServers"].get(&own.name) {
        Some(Value::Null) | None => AgentAppState::NotAdded,
        Some(found) => entry(found.get("command"), own),
    }
}

/// Without the folders that come twice.
fn joined<'a>(folders: impl Iterator<Item = &'a str>) -> String {
    let mut all: Vec<&str> = vec![];
    for folder in folders.filter(|f| !f.is_empty()) {
        if !all.contains(&folder) {
            all.push(folder);
        }
    }
    all.join(":")
}

fn find(name: &str, path: &str) -> Option<PathBuf> {
    let good = |file: &PathBuf| {
        file.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let all = path.split(':').filter(|f| !f.is_empty());
    all.map(|f| Path::new(f).join(name)).find(good)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").unwrap_or_default().into()
}

/// What the core knows about them.
#[derive(Default)]
pub(crate) struct Apps {
    /// `None`: a build without the program, and each test that gives none.
    own: Option<AgentProgram>,
    path: OnceCell<String>,
}

impl Apps {
    pub(crate) fn new(own: Option<AgentProgram>) -> Self {
        Self {
            own,
            path: OnceCell::new(),
        }
    }
}

impl Core {
    /// What a command prints. `None`: it failed, or it took too long.
    async fn command(&self, mut command: Command, most: Duration) -> Option<String> {
        let works = self.meetings.works();
        let work = works.output(&mut command);
        let (end, out) = tokio::time::timeout(most, work).await.ok()?.ok()?;
        let good = end.success();
        good.then(|| String::from_utf8_lossy(&out).into_owned())
    }

    /// The folders of the shell of the person. macOS does not give them to an app.
    async fn search_path(&self, own: &AgentProgram) -> String {
        if let Some(path) = &own.path {
            return path.clone();
        }
        let path = self.apps.path.get_or_init(|| async {
            let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty());
            let mut command = Command::new(shell.as_deref().unwrap_or("/bin/zsh"));
            command.args(["-ilc", &format!("echo \"{MARK}$PATH\"")]);
            let out = self.command(command, SHELL).await.unwrap_or_default();
            let line = out.lines().rev().find_map(|l| l.split_once(MARK));
            let local = home().join(".local/bin");
            let local = local.to_string_lossy();
            let known = [&*local, "/opt/homebrew/bin", "/usr/local/bin"];
            let shell = line.map_or("", |(_, path)| path.trim()).split(':');
            joined(shell.chain(known))
        });
        path.await.clone()
    }

    async fn run_app(&self, file: &Path, path: &str, args: &[impl AsRef<str>]) -> Option<String> {
        let mut command = Command::new(file);
        command.args(args.iter().map(AsRef::as_ref));
        command.env("PATH", path).current_dir(home());
        self.command(command, COMMAND).await
    }

    async fn app_state(&self, app: AgentApp, own: &AgentProgram, path: &str) -> AgentAppState {
        let Some(file) = find(name(app), path) else {
            return AgentAppState::NotFound;
        };
        if app == AgentApp::Pi {
            let folder = std::env::var_os("PI_CODING_AGENT_DIR").filter(|f| !f.is_empty());
            let folder = own.pi.clone().map(PathBuf::from).or(folder.map(Into::into));
            let folder = folder.unwrap_or_else(|| home().join(".pi/agent"));
            let text = std::fs::read_to_string(folder.join("mcp.json")).ok();
            return parse_pi(text.as_deref(), own);
        }
        let mut args = vec!["mcp", "get", &own.name];
        if app == AgentApp::Codex {
            args.push("--json");
        }
        parse_get(app, self.run_app(&file, path, &args).await.as_deref(), own)
    }

    async fn agent_row(&self, app: AgentApp, own: &AgentProgram) -> AgentAppRow {
        let path = self.search_path(own).await;
        AgentAppRow {
            app,
            state: self.app_state(app, own, &path).await,
            add: add_command(app, own),
            remove: remove_command(app, own),
        }
    }

    async fn agent_apps(&self) -> Vec<AgentAppRow> {
        let Some(own) = &self.apps.own else {
            return vec![];
        };
        let [claude, pi, codex] = APPS.map(|app| self.agent_row(app, own));
        let (claude, pi, codex) = tokio::join!(claude, pi, codex);
        vec![claude, pi, codex]
    }

    /// Takes the place of another entry. After a fault the other one is there again.
    async fn replace_in_claude(&self, file: &Path, path: &str, own: &AgentProgram) {
        let run = async |args: &[&str]| self.run_app(file, path, args).await.is_some();
        // What is there, as it is. The command only prints a part of it, so this reads the file and writes nothing. An
        // entry of a project is not in it, and then there is nothing to remove.
        let Ok(text) = std::fs::read(claude_file(own)) else {
            return;
        };
        let all: Value = serde_json::from_slice(&text).unwrap_or_default();
        let old = all["mcpServers"].get(&own.name).map(Value::to_string);
        let add = |name: &str, entry: &str| {
            ["mcp", "add-json", "-s", "user", name, entry].map(str::to_owned)
        };
        let new = claude_entry(own);
        if let Some(old) = &old {
            // First under another name. When that does not work, the old entry stays where it is.
            let (trial, entry) = (format!("{}-trial", own.name), &new);
            let works = run(&add(&trial, entry).each_ref().map(|a| &**a)).await;
            run(&["mcp", "remove", "-s", "user", &trial]).await;
            if !works || !run(&remove_args(AgentApp::Claude, own)).await {
                return;
            }
            for entry in [entry, old, old, old] {
                if run(&add(&own.name, entry).each_ref().map(|a| &**a)).await {
                    return;
                }
            }
            return;
        }
        run(&add(&own.name, &new).each_ref().map(|a| &**a)).await;
    }

    async fn change_app(&self, app: AgentApp, add: Option<bool>) -> Result<AgentAppRow, CoreError> {
        let none = || CoreError::Helper {
            text: "This build has no program for the agents.".into(),
        };
        let own = self.apps.own.as_ref().ok_or_else(none)?;
        let before = self.agent_row(app, own).await;
        let path = self.search_path(own).await;
        let Some(file) = find(name(app), &path) else {
            return Ok(before);
        };
        let (wanted, word) = match add {
            Some(replaces) => {
                // The person did not see this other entry, so it stays.
                if before.state == AgentAppState::Other && !replaces {
                    return Ok(before);
                }
                if before.state == AgentAppState::Added {
                    return Ok(before);
                }
                // Claude Code refuses a name that is there. The others replace it in one step.
                if app == AgentApp::Claude && before.state == AgentAppState::Other {
                    self.replace_in_claude(&file, &path, own).await;
                } else {
                    self.run_app(&file, &path, &add_args(app, own)).await;
                }
                (true, "add")
            }
            None => {
                // Never the one of another program.
                if before.state != AgentAppState::Added {
                    return Ok(before);
                }
                self.run_app(&file, &path, &remove_args(app, own)).await;
                (false, "remove")
            }
        };
        // Only what the app says now counts.
        let after = self.agent_row(app, own).await;
        match (after.state == AgentAppState::Added) == wanted {
            true => Ok(after),
            false => Err(CoreError::Helper {
                text: format!("Openstyle could not {word} itself."),
            }),
        }
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// The AI apps, in the order of the screen. It asks each one, so it takes some seconds. Empty: this build has no
    /// program for them.
    pub async fn agent_apps(&self) -> Vec<AgentAppRow> {
        let core = self.0.clone();
        run(async move { core.agent_apps().await }).await
    }

    /// `replaces`: the person saw that another Openstyle is there. Without it, that one stays, and the row says so. An
    /// error: it did not work, and the person can run the command.
    pub async fn add_agent_app(
        &self,
        app: AgentApp,
        replaces: bool,
    ) -> Result<AgentAppRow, CoreError> {
        let core = self.0.clone();
        run(async move { core.change_app(app, Some(replaces)).await }).await
    }

    pub async fn remove_agent_app(&self, app: AgentApp) -> Result<AgentAppRow, CoreError> {
        let core = self.0.clone();
        run(async move { core.change_app(app, None).await }).await
    }
}
