//! What the app and the program `openstyle-mcp` both know: the tools, the check of their input, and the door
//! between the two processes.
pub mod check;
pub mod door;

use serde_json::Value;
use std::sync::LazyLock;

/// The answer of `tools/list` of the Electron app. `tests/fake-providers` compares it with the real server.
static TOOLS: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("tools.json")).expect("tools.json is part of the program")
});

/// Name, description, input schema and hints of each tool, as MCP gives them.
pub fn tools() -> &'static [Value] {
    &TOOLS
}

pub fn tool(name: &str) -> Option<&'static Value> {
    tools().iter().find(|t| t["name"] == name)
}

/// The settings that an agent can change: those of the Electron app that do something in this app. Permissions,
/// secrets and the access of the agents are not here.
static SETTINGS: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("settings.json"))
        .expect("settings.json is part of the program")
});

/// Key, type, allowed values and description of each setting.
pub fn settings() -> &'static [Value] {
    &SETTINGS
}

pub const ACCESS_OFF: &str = "Agent access is off. Turn on Settings > Agents (MCP) in Openstyle.";
pub const NOT_RUNNING: &str = "Openstyle is not running. Start the app, then try again.";
