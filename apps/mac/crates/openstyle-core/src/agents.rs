//! The tools that the agents call through the door (`openstyle-agents`). The names, the answers and the sentences are
//! those of the Electron app.
mod history;
mod vocabulary;

use crate::{Core, CoreError, OpenstyleCore, database};
use openstyle_agents::{ACCESS_OFF, check, door::Answer, door::Question, tool};
use openstyle_db::agents::Cut;
use serde_json::{Value, json};
use std::sync::Arc;

const CONFIRM: &str = "Ask the user, then call again with confirm: true";

/// A sentence for the agent.
struct No(String);

impl No {
    fn found(what: &str) -> Self {
        Self(format!("Not found (404): {what}"))
    }

    fn bad(why: impl std::fmt::Display) -> Self {
        Self(format!("Error (400): {why}"))
    }
}

impl From<CoreError> for No {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::Invalid { text } | CoreError::Setup { text } => Self::bad(text),
            CoreError::Conflict { text } => Self(format!("Conflict (409): {text}")),
            other => Self(format!("Error (500): {other}")),
        }
    }
}

impl From<openstyle_db::Error> for No {
    fn from(error: openstyle_db::Error) -> Self {
        database(error).into()
    }
}

/// The input of a tool, after the check against its schema.
struct Args(Value);

impl Args {
    fn text(&self, key: &str) -> Option<&str> {
        self.0[key].as_str()
    }

    /// A field that the schema needs.
    fn needed(&self, key: &str) -> &str {
        self.text(key).unwrap_or_default()
    }

    fn number(&self, key: &str) -> Option<i64> {
        self.0[key].as_i64()
    }

    fn cut(&self) -> Cut {
        Cut {
            limit: self.number("limit").unwrap_or(20),
            offset: self.number("offset").unwrap_or(0),
        }
    }
}

/// One page of a list. `total` counts all items, also the ones after it.
fn page(cut: Cut, (items, total): (Vec<Value>, i64)) -> Value {
    let end = cut.offset + items.len() as i64;
    json!({
        "total": total,
        "offset": cut.offset,
        "limit": cut.limit,
        "next_offset": (end < total).then_some(end),
        "items": items,
    })
}

impl Core {
    async fn answer_agent(self: &Arc<Self>, question: Question) -> Answer {
        // No row means on, as in the Electron app. An error keeps the door closed.
        match self.db().setting("mcp_enabled") {
            Ok(value) if value.as_deref() != Some("false") => {}
            _ => return Answer::Off(ACCESS_OFF.into()),
        }
        let Some(name) = question.tool else {
            return Answer::Done("{}".into());
        };
        let Some(tool) = tool(&name) else {
            return Answer::Wrong(format!("Tool {name} not found"));
        };
        let args = match check::input(tool, &question.args) {
            Ok(args) => Args(args),
            Err(why) => return Answer::Wrong(why),
        };
        let deletes = tool["annotations"]["destructiveHint"] == true;
        if deletes && args.0["confirm"] != true {
            return Answer::Wrong(CONFIRM.into());
        }
        match self.run_tool(&name, &args, &question.agent).await {
            Ok(data) => Answer::Done(data.to_string()),
            Err(No(why)) => Answer::Wrong(why),
        }
    }

    async fn run_tool(
        self: &Arc<Self>,
        name: &str,
        args: &Args,
        _agent: &str,
    ) -> Result<Value, No> {
        match name {
            "list_vocabulary" => self.list_vocabulary(args),
            "add_vocabulary" => self.add_vocabulary(args),
            "update_vocabulary" => self.update_vocabulary(args),
            "delete_vocabulary" => self.delete_vocabulary(args),
            "list_dictations" => self.list_dictations(args),
            "get_dictation" => self.get_dictation(args),
            "delete_dictation" => self.delete_dictation(args),
            _ => Err(No(format!(
                "{name} is not in this version of Openstyle yet."
            ))),
        }
    }
}

impl OpenstyleCore {
    /// What the door gives for a question. The tests ask without the door.
    pub async fn answer_agent(&self, question: Question) -> Answer {
        self.0.answer_agent(question).await
    }
}
