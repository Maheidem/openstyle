//! How Openstyle adds itself to Claude Code, pi and Codex, against the installer of the Electron app
//! (tools/electron-db/agents.mjs). The commands are false ones in a folder of the test. No real one runs.
use openstyle_core::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const MAC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
/// A path that the shell would take apart.
const PROGRAM: &str = "/Apps/It's $HOME \"Open\" `style`/openstyle-mcp";
const ARGS: [&str; 2] = ["--user-data", "/a folder/with \\ and 'this'"];
const APPS: [(AgentApp, &str); 3] = [
    (AgentApp::Claude, "claude"),
    (AgentApp::Pi, "pi"),
    (AgentApp::Codex, "codex"),
];

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

/// A command that keeps one entry as the real one does, and writes down how it was called. `broken` in the folder:
/// `add` and `remove` fail. `slow`: it never ends.
fn command(folder: &Path, name: &str) {
    let text = r#"#!/usr/bin/python3 -I
import json, os, sys, time
here = os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0])))
name, args = os.path.basename(sys.argv[0]), sys.argv[1:]
with open(f"{here}/{name}.calls", "a") as calls: calls.write(json.dumps(args) + "\n")
if os.path.exists(f"{here}/slow"): time.sleep(600)
file = f"{here}/pi/mcp.json" if name == "pi" else f"{here}/.{name}.json"
all = json.load(open(file)) if os.path.exists(file) else {"mcpServers": {}}
what = args[1]
target = {"get": 2, "add": 2, "add-json": 4, "remove": len(args) - 1}[what]
target = args[target]
entry = all["mcpServers"].get(target)
def save(value):
    all["mcpServers"].pop(target, None)
    if value: all["mcpServers"][target] = value
    json.dump(all, open(file, "w"))
if what == "get":
    if not entry: sys.exit("no such server")
    if name == "claude": print("openstyle:\n  Scope: User config\n  Type: stdio\n  Command: " + entry["command"] + "\n  Args: x")
    else: print(json.dumps({"name": "openstyle", "transport": {"type": "stdio", **entry}}))
    sys.exit()
if os.path.exists(f"{here}/broken"): sys.exit("it does not work")
# The n-th add of the folder fails, and the ones after it.
if what.startswith("add") and os.path.exists(f"{here}/adds"):
    left = int(open(f"{here}/adds").read())
    open(f"{here}/adds", "w").write(str(left - 1))
    if left == 0: sys.exit("not now")
    if left < 0 and os.path.exists(f"{here}/adds-stay"): sys.exit("not now")
if what == "add-json":
    if entry: sys.exit("MCP server openstyle already exists in user config")
    save(json.loads(args[5]))
elif what == "add": save({"command": args[4], "args": args[5:]})
elif what == "remove": save(None)
"#;
    let file = folder.join("bin").join(name);
    fs::write(&file, text).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The folder of one of the two apps.
struct Side(tempfile::TempDir);

impl Side {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["bin", "pi"] {
            fs::create_dir(dir.path().join(folder)).unwrap();
        }
        Self(dir)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    /// An entry with this program, or none.
    fn entry(&self, app: &str, program: Option<&str>) {
        let all = program.map(|p| json!({ "openstyle": { "command": p, "args": [] } }));
        let text = json!({ "mcpServers": all.unwrap_or(json!({})) }).to_string();
        let file = if app == "pi" {
            "pi/mcp.json".into()
        } else {
            format!(".{app}.json")
        };
        fs::write(self.path(&file), text).unwrap();
    }
    /// What the commands have at the end, and how they were called.
    fn end(&self, app: &str) -> (Value, String) {
        let file = if app == "pi" {
            "pi/mcp.json".into()
        } else {
            format!(".{app}.json")
        };
        let entry = fs::read_to_string(self.path(&file)).unwrap_or_default();
        let calls = fs::read_to_string(self.path(&format!("{app}.calls"))).unwrap_or_default();
        (serde_json::from_str(&entry).unwrap_or_default(), calls)
    }
    fn core(&self) -> Arc<OpenstyleCore> {
        let text = |name: &str| self.path(name).to_string_lossy().into_owned();
        let agents = AgentProgram {
            name: "openstyle".into(),
            program: PROGRAM.into(),
            args: ARGS.map(Into::into).into(),
            path: Some(format!("{}:/usr/bin:/bin", text("bin"))),
            pi: Some(text("pi")),
            claude: Some(text("")),
        };
        let programs = Programs {
            agents: Some(agents),
            ..Programs::default()
        };
        let vec0 = format!("{MAC}/../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
        OpenstyleCore::new(text("data"), vec0, programs, Arc::new(NoSecrets)).unwrap()
    }
    /// The answers of the Electron app to these questions.
    fn electron(&self, asks: &[Value]) -> Vec<Value> {
        let mut child = Command::new("node")
            .arg(format!("{MAC}/tools/electron-db/agents.mjs"))
            .args([self.path("bin"), self.path("")])
            .arg(PROGRAM)
            .args(ARGS)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut to = child.stdin.take().unwrap();
        for ask in asks {
            writeln!(to, "{ask}").unwrap();
        }
        drop(to);
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let answers = lines.filter_map(|l| {
            let line = l.unwrap();
            let text = line.strip_prefix('\u{1e}')?;
            Some(serde_json::from_str(text).unwrap())
        });
        let answers: Vec<Value> = answers.collect();
        child.wait().unwrap();
        assert_eq!(answers.len(), asks.len());
        answers
    }
}

fn word(state: AgentAppState) -> &'static str {
    match state {
        AgentAppState::NotFound => "not-found",
        // The Electron app does not tell them apart.
        AgentAppState::NotAdded | AgentAppState::Other => "not-added",
        AgentAppState::Added => "added",
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_calls_as_the_electron_app() {
    for before in [None, Some("/other/openstyle-mcp"), Some(PROGRAM)] {
        for broken in [false, true] {
            for (app, name) in APPS {
                let (real, own) = (Side::new(), Side::new());
                for side in [&real, &own] {
                    command(side.0.path(), name);
                    side.entry(name, before);
                    if broken {
                        fs::write(side.path("broken"), "").unwrap();
                    }
                }
                let what = format!("{name}, before: {before:?}, broken: {broken}");
                let asks = [
                    json!(["list"]),
                    json!(["add", name]),
                    json!(["remove", name]),
                ];
                let theirs = real.electron(&asks);
                let core = own.core();
                let rows = core.agent_apps().await;
                for (row, theirs) in rows.iter().zip(theirs[0].as_array().unwrap()) {
                    assert_eq!(word(row.state), theirs["state"], "{what}");
                    assert_eq!(row.add, theirs["fallbackCommand"], "{what}");
                }
                let added = core.add_agent_app(app, true).await;
                let state = added.as_ref().map_or("failed", |r| word(r.state));
                assert_eq!(state, theirs[1]["state"], "{what}");
                let removed = core.remove_agent_app(app).await;
                let state = removed.as_ref().map_or("added", |r| word(r.state));
                assert_eq!(state, theirs[2]["state"], "{what}");
                let (theirs, ours) = (real.end(name), own.end(name));
                assert_eq!(theirs.0, ours.0, "{what}");
                // Only the calls that change something. This app looks more often, and it removes nothing that is not its own.
                let changes = |calls: &str| -> Vec<String> {
                    // Nor the trial before it replaces an entry.
                    let all = calls
                        .lines()
                        .filter(|c| !c.contains("\"get\"") && !c.contains("openstyle-trial"));
                    all.map(Into::into).collect()
                };
                let mut theirs = changes(&theirs.1);
                if broken && before != Some(PROGRAM) {
                    theirs.pop();
                }
                // The Electron app removes the other entry before it knows that the add works.
                if broken && app == AgentApp::Claude && before.is_some_and(|b| b != PROGRAM) {
                    theirs.clear();
                }
                assert_eq!(changes(&ours.1), theirs, "{what}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_openstyle_stays_until_the_person_agrees() {
    for (app, name) in APPS {
        let side = Side::new();
        command(side.0.path(), name);
        side.entry(name, Some("/other/openstyle-mcp"));
        let (core, before) = (side.core(), side.end(name).0);
        let state = |rows: Vec<AgentAppRow>| rows.iter().find(|r| r.app == app).unwrap().state;
        assert_eq!(state(core.agent_apps().await), AgentAppState::Other);
        // The screen was older than the entry.
        let row = core.add_agent_app(app, false).await.unwrap();
        assert_eq!(row.state, AgentAppState::Other);
        let row = core.remove_agent_app(app).await.unwrap();
        assert_eq!(row.state, AgentAppState::Other);
        assert_eq!(side.end(name).0, before, "{name}");
        let row = core.add_agent_app(app, true).await.unwrap();
        assert_eq!(row.state, AgentAppState::Added);
        assert_eq!(
            side.end(name).0["mcpServers"]["openstyle"]["command"],
            PROGRAM
        );
    }
}

/// The command of Claude Code fails in the middle. The entry of the other program is there as before, with all its fields.
#[tokio::test(flavor = "multi_thread")]
async fn a_fault_keeps_the_entry_of_another_openstyle() {
    let other = json!({ "type": "stdio", "command": "/other/openstyle-mcp", "args": ["a b", "--x"], "env": { "KEY": "it's \"1\"" } });
    // `adds`: how many work before one fails. The first one is the trial, and the second one is the real one.
    for (adds, stays) in [(0, true), (0, false), (1, false)] {
        let side = Side::new();
        command(side.0.path(), "claude");
        let all = json!({ "mcpServers": { "openstyle": other, "more": { "command": "x" } } });
        fs::write(side.path(".claude.json"), all.to_string()).unwrap();
        fs::write(side.path("adds"), adds.to_string()).unwrap();
        if stays {
            fs::write(side.path("adds-stay"), "").unwrap();
        }
        let core = side.core();
        assert!(
            core.add_agent_app(AgentApp::Claude, true).await.is_err(),
            "{adds} {stays}"
        );
        assert_eq!(side.end("claude").0, all, "{adds} {stays}");
        let state = core.agent_apps().await[0].state;
        assert_eq!(state, AgentAppState::Other);
        // Then it works, and the trial is gone.
        fs::remove_file(side.path("adds")).unwrap();
        let row = core.add_agent_app(AgentApp::Claude, true).await.unwrap();
        assert_eq!(row.state, AgentAppState::Added);
        let end = side.end("claude").0;
        assert_eq!(end["mcpServers"].as_object().unwrap().len(), 2);
        assert_eq!(end["mcpServers"]["openstyle"]["command"], PROGRAM);
    }
}

/// The commands for Terminal do the same there.
#[test]
fn the_commands_work_in_a_shell() {
    let side = Side::new();
    for (_, name) in APPS {
        command(side.0.path(), name);
    }
    let rows = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(side.core().agent_apps());
    assert_eq!(rows.len(), 3);
    let shell = |text: &str| {
        let path = format!("{}:/usr/bin:/bin", side.path("bin").display());
        let end = Command::new("/bin/zsh")
            .args(["-fc", text])
            .env("PATH", path)
            .status();
        assert!(end.unwrap().success(), "{text}");
    };
    for (row, (_, name)) in rows.iter().zip(APPS) {
        shell(&row.add);
        let entry = side.end(name).0["mcpServers"]["openstyle"].clone();
        assert_eq!(
            [&entry["command"], &entry["args"]],
            [&json!(PROGRAM), &json!(ARGS)]
        );
        shell(&row.remove);
        assert_eq!(side.end(name).0["mcpServers"], json!({}));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_runs_without_our_program_or_after_the_end() {
    let side = Side::new();
    command(side.0.path(), "claude");
    fs::write(side.path("slow"), "").unwrap();
    let core = side.core();
    let (asks, began) = (core.clone(), Instant::now());
    let work = tokio::spawn(async move { asks.agent_apps().await });
    while side.end("claude").1.is_empty() {
        assert!(began.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // The end of the app does not wait for a command that hangs.
    let (ends, began) = (core.clone(), Instant::now());
    tokio::task::spawn_blocking(move || ends.stop())
        .await
        .unwrap();
    assert!(began.elapsed() < Duration::from_secs(5));
    work.await.unwrap();

    let vec0 = format!("{MAC}/../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    let data = side.path("other").to_string_lossy().into_owned();
    let core = OpenstyleCore::new(data, vec0, Programs::default(), Arc::new(NoSecrets)).unwrap();
    assert!(core.agent_apps().await.is_empty());
    assert!(core.add_agent_app(AgentApp::Claude, true).await.is_err());
}
