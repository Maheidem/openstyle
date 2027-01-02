//! The MCP server that an agent tool (Claude Code, pi, Codex) starts. It is in the app at
//! `Contents/Resources/mcp/openstyle-mcp`, the place that these tools have in their settings since the Electron app.
//!
//! It speaks MCP on stdin and stdout and hands each call to the running app. Without the app, or with the access off,
//! it has one tool that says why, and it tells the agent when the real tools are back.
use openstyle_agents::{
    door::{Answer, Question, ask},
    tool, tools,
};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
        SubscriptionFilter, Tool,
    },
    service::{NotificationContext, RequestContext, SubscriptionContext},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::sync::watch;

const STATUS: &str = "openstyle_status";
/// How often the program looks for the app while the real tools are not there.
const LOOK: Duration = Duration::from_secs(5);

/// The one tool without the app.
static STATUS_TOOL: LazyLock<Value> = LazyLock::new(|| {
    json!({
        "name": STATUS,
        "description": "Explains why the Openstyle tools are not available now, and what to do. Call it, then tell the user the answer.",
        "inputSchema": { "type": "object", "properties": {} },
        "annotations": { "readOnlyHint": true, "openWorldHint": false },
    })
});

fn as_tool(value: &Value) -> Tool {
    serde_json::from_value(value.clone()).expect("tools.json has the shape of MCP")
}

/// Which list the agent has: `None` before the first one, then if it is the real one.
type Shown = Option<bool>;

struct Server {
    folder: PathBuf,
    version: String,
    shown: Arc<watch::Sender<Shown>>,
}

impl Server {
    async fn ask(&self, agent: String, tool: Option<String>, args: Value) -> Answer {
        let answer = ask(&self.folder, &Question { agent, tool, args }).await;
        let real = !matches!(answer, Answer::Off(_));
        self.shown.send_if_modified(|shown| {
            let other = *shown != Some(real);
            *shown = Some(real);
            other
        });
        answer
    }
}

fn agent(context: &RequestContext<RoleServer>) -> String {
    match context.client_info() {
        Some(client) => format!("{}/{}", client.name, client.version),
        None => "unknown".into(),
    }
}

/// Waits until the agent has the wrong list.
async fn changed(shown: &mut watch::Receiver<Shown>) -> bool {
    let before = *shown.borrow_and_update();
    while shown.changed().await.is_ok() {
        if before.is_some() && *shown.borrow_and_update() != before {
            return true;
        }
        if before.is_none() {
            // The first answer is the list itself.
            return false;
        }
    }
    std::future::pending().await
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let can = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed()
            .build();
        ServerConfig::new(can)
            .with_server_info(Implementation::new("openstyle", self.version.clone()))
    }

    async fn list_tools(
        &self,
        _page: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let list = match self.ask(agent(&context), None, Value::Null).await {
            Answer::Off(_) => vec![as_tool(&STATUS_TOOL)],
            _ => tools().iter().map(as_tool).collect(),
        };
        Ok(ListToolsResult::with_all_items(list))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.to_string();
        let status = name == STATUS;
        if !status && tool(&name).is_none() {
            return Err(ErrorData::invalid_params(
                format!("Tool {name} not found"),
                None,
            ));
        }
        let args = Value::Object(request.arguments.unwrap_or_default());
        let ask = self.ask(agent(&context), (!status).then_some(name), args);
        let text = |text: String| vec![ContentBlock::text(text)];
        Ok(match ask.await {
            Answer::Done(_) if status => CallToolResult::success(text(
                "Openstyle is running, and its tools are available. Read the tool list again."
                    .into(),
            )),
            Answer::Done(json) => CallToolResult::success(text(json)),
            Answer::Wrong(why) | Answer::Off(why) => CallToolResult::error(text(why)),
        }
        .into())
    }

    /// The agents before the protocol of 2026-07-28 hear of a new list without a question.
    async fn on_initialized(&self, context: NotificationContext<RoleServer>) {
        let mut shown = self.shown.subscribe();
        tokio::spawn(async move {
            loop {
                if changed(&mut shown).await
                    && context.peer.notify_tool_list_changed().await.is_err()
                {
                    return;
                }
            }
        });
    }

    /// The later ones ask for it.
    fn accepted_subscription_filter(&self, _: &SubscriptionFilter) -> Option<SubscriptionFilter> {
        Some(SubscriptionFilter::builder().tools_list_changed().build())
    }

    async fn listen(&self, context: SubscriptionContext) -> Result<(), ErrorData> {
        let mut shown = self.shown.subscribe();
        loop {
            tokio::select! {
                () = context.cancelled() => return Ok(()),
                other = changed(&mut shown) => {
                    if other && context.sink().notify_tool_list_changed().await.is_err() {
                        return Ok(());
                    }
                }
            }
        }
    }
}

/// The values of the app around this program. `Openstyle` and `unknown` outside of an app.
fn bundle() -> (String, String) {
    let here = std::env::current_exe().and_then(|p| p.canonicalize());
    let info = here
        .ok()
        .and_then(|p| Some(p.ancestors().nth(3)?.join("Info.plist")));
    let value = |key: &str| {
        let out = std::process::Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(info.as_ref()?)
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?.trim().to_string();
        (out.status.success() && !text.is_empty()).then_some(text)
    };
    (
        value("CFBundleName").unwrap_or_else(|| "Openstyle".into()),
        value("CFBundleShortVersionString").unwrap_or_else(|| "unknown".into()),
    )
}

/// The data folder: `--user-data <folder>`, `OPENSTYLE_USER_DATA`, or the one of the app around this program.
fn folder(name: &str) -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let given = match arg.strip_prefix("--user-data") {
            Some("") => args.next(),
            Some(rest) => rest.strip_prefix('=').map(Into::into),
            None => None,
        };
        if let Some(given) = given.filter(|g| !g.is_empty()) {
            return given.into();
        }
    }
    let var = |key| std::env::var_os(key).filter(|v| !v.is_empty());
    if let Some(given) = var("OPENSTYLE_USER_DATA") {
        return given.into();
    }
    let home = var("HOME").unwrap_or_default();
    Path::new(&home)
        .join("Library/Application Support")
        .join(name)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (name, version) = bundle();
    let shown = Arc::new(watch::Sender::new(None));
    let server = Server {
        folder: folder(&name),
        version,
        shown: shown.clone(),
    };
    let look = Server {
        folder: server.folder.clone(),
        version: String::new(),
        shown: shown.clone(),
    };
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(LOOK).await;
            if *shown.borrow() == Some(false) {
                look.ask(name.clone(), None, Value::Null).await;
            }
        }
    });
    server
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    // The thread that waits for stdin does not end by itself.
    std::process::exit(0);
}
