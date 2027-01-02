//! The program as an agent starts it, with a false app behind the door.
use openstyle_agents::{
    ACCESS_OFF, NOT_RUNNING,
    door::{Answer, Door, Question, open},
    tools,
};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    runtime::Handle,
    time::timeout,
};

struct Agent {
    _child: Child,
    to: ChildStdin,
    from: Lines<BufReader<ChildStdout>>,
}

impl Agent {
    fn start(folder: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_openstyle-mcp"))
            .arg("--user-data")
            .arg(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        Self {
            to: child.stdin.take().unwrap(),
            from: BufReader::new(child.stdout.take().unwrap()).lines(),
            _child: child,
        }
    }

    async fn say(&mut self, message: Value) {
        let line = format!("{message}\n");
        self.to.write_all(line.as_bytes()).await.unwrap();
    }

    async fn hear(&mut self) -> Value {
        let line = timeout(Duration::from_secs(20), self.from.next_line()).await;
        serde_json::from_str(&line.expect("an answer").unwrap().expect("a line")).unwrap()
    }

    async fn ask(&mut self, method: &str, params: Value) -> Value {
        self.say(json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params }))
            .await;
        let answer = self.hear().await;
        assert_eq!(answer["id"], 7, "{answer}");
        answer
    }

    /// The start of the agents before 2026-07-28.
    async fn hello(&mut self, version: &str) -> Value {
        let hello = json!({
            "protocolVersion": version, "capabilities": {},
            "clientInfo": { "name": "claude-code", "version": "9.1" },
        });
        let answer = self.ask("initialize", hello).await;
        self.say(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await;
        answer["result"].clone()
    }
}

fn app(folder: &Path, answer: impl Fn(Question) -> Answer + Send + Sync + 'static) -> Door {
    open(&Handle::current(), folder, move |q| {
        std::future::ready(answer(q))
    })
    .unwrap()
}

/// Gives the question back.
fn echo(folder: &Path) -> Door {
    app(folder, |q| Answer::Done(serde_json::to_string(&q).unwrap()))
}

fn names(list: &Value) -> Vec<&str> {
    let all = list["result"]["tools"].as_array().unwrap();
    all.iter().map(|t| t["name"].as_str().unwrap()).collect()
}

fn call(tool: &str, args: Value) -> Value {
    json!({ "name": tool, "arguments": args })
}

#[tokio::test]
async fn an_agent_hears_when_the_app_comes_and_goes() {
    let folder = tempfile::tempdir().unwrap();
    let mut agent = Agent::start(folder.path());
    let hello = agent.hello("2025-06-18").await;
    assert_eq!(hello["protocolVersion"], "2025-06-18");
    assert_eq!(hello["serverInfo"]["name"], "openstyle");
    assert_eq!(hello["capabilities"]["tools"]["listChanged"], true);
    let list = agent.ask("tools/list", json!({})).await;
    assert_eq!(names(&list), ["openstyle_status"]);
    for tool in ["openstyle_status", "list_tags"] {
        let said = agent.ask("tools/call", call(tool, json!({}))).await;
        assert_eq!(said["result"]["isError"], true);
        assert_eq!(said["result"]["content"][0]["text"], NOT_RUNNING);
    }

    let door = echo(folder.path());
    let word = agent.hear().await;
    assert_eq!(word["method"], "notifications/tools/list_changed");
    let list = agent.ask("tools/list", json!({})).await;
    assert_eq!(list["result"]["tools"], json!(tools()));
    let args = json!({ "query": "maçã", "k": 3 });
    let said = agent
        .ask("tools/call", call("search_meetings", args.clone()))
        .await;
    assert_ne!(said["result"]["isError"], true);
    let text = said["result"]["content"][0]["text"].as_str().unwrap();
    let asked: Question = serde_json::from_str(text).unwrap();
    assert_eq!(asked.agent, "claude-code/9.1");
    assert_eq!(asked.tool.as_deref(), Some("search_meetings"));
    assert_eq!(asked.args, args);
    let unknown = agent.ask("tools/call", call("nope", json!({}))).await;
    let error = json!({ "code": -32602, "message": "Tool nope not found" });
    assert_eq!(unknown["error"], error);

    drop(door);
    agent
        .say(json!({
            "jsonrpc": "2.0", "id": 8, "method": "tools/call",
            "params": call("list_tags", json!({})),
        }))
        .await;
    // The order of the answer and the word is free.
    let mut both = [agent.hear().await, agent.hear().await];
    both.sort_by_key(|m| m["id"].is_null());
    assert_eq!(both[0]["result"]["content"][0]["text"], NOT_RUNNING);
    assert_eq!(both[1]["method"], "notifications/tools/list_changed");
}

#[tokio::test]
async fn with_the_access_off_the_agent_hears_why() {
    let folder = tempfile::tempdir().unwrap();
    let _door = app(folder.path(), |_| Answer::Off(ACCESS_OFF.into()));
    let mut agent = Agent::start(folder.path());
    // A version that the program does not know gives the newest one with this start.
    let hello = agent.hello("2024-10-07").await;
    assert_eq!(hello["protocolVersion"], "2025-11-25");
    let list = agent.ask("tools/list", json!({})).await;
    assert_eq!(names(&list), ["openstyle_status"]);
    let said = agent
        .ask("tools/call", call("openstyle_status", json!({})))
        .await;
    assert_eq!(said["result"]["content"][0]["text"], ACCESS_OFF);
}

#[tokio::test]
async fn a_sentence_of_the_app_is_an_error_of_the_tool() {
    let folder = tempfile::tempdir().unwrap();
    let _door = app(folder.path(), |_| Answer::Wrong("Not found (404)".into()));
    let mut agent = Agent::start(folder.path());
    agent.hello("2025-11-25").await;
    let said = agent.ask("tools/call", call("list_tags", json!({}))).await;
    assert_eq!(said["result"]["isError"], true);
    assert_eq!(said["result"]["content"][0]["text"], "Not found (404)");
}

/// The protocol of 2026-07-28 has no start: each message says who asks.
#[tokio::test]
async fn an_agent_of_the_newest_protocol_works_too() {
    let folder = tempfile::tempdir().unwrap();
    let mut agent = Agent::start(folder.path());
    let with_meta = |mut params: Value| {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": { "name": "pi", "version": "2" },
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        params
    };
    let found = agent.ask("server/discover", with_meta(json!({}))).await;
    assert!(
        found["result"]["capabilities"]["tools"].is_object(),
        "{found}"
    );
    let list = agent.ask("tools/list", with_meta(json!({}))).await;
    assert_eq!(names(&list), ["openstyle_status"]);
    let wants = json!({ "notifications": { "toolsListChanged": true } });
    agent
        .say(json!({
            "jsonrpc": "2.0", "id": "sub", "method": "subscriptions/listen",
            "params": with_meta(wants),
        }))
        .await;
    let heard = agent.hear().await;
    assert_eq!(heard["method"], "notifications/subscriptions/acknowledged");
    let _door = echo(folder.path());
    let word = agent.hear().await;
    assert_eq!(word["method"], "notifications/tools/list_changed");
    let said = agent
        .ask("tools/call", with_meta(call("list_tags", json!({}))))
        .await;
    let text = said["result"]["content"][0]["text"].as_str().unwrap();
    let asked: Question = serde_json::from_str(text).unwrap();
    assert_eq!(asked.agent, "pi/2");
}
