//! The tools that the agents call through the door (`openstyle-agents`). The names, the answers and the sentences are
//! those of the Electron app.
mod ask;
mod folders;
mod history;
mod items;
mod meetings;
mod settings;
mod vocabulary;

use crate::{Core, CoreError, OpenstyleCore, database};
use openstyle_agents::{ACCESS_OFF, check, door::Answer, door::Question, tool};
use openstyle_db::agents::Cut;
use openstyle_providers::js;
use serde_json::{Value, json};
use std::sync::Arc;

const CONFIRM: &str = "Ask the user, then call again with confirm: true";

/// A sentence for the agent.
struct No(String);

impl No {
    fn found(what: &str) -> Self {
        Self(format!("Not found (404): {what}"))
    }

    fn conflict(why: impl std::fmt::Display) -> Self {
        Self(format!("Conflict (409): {why}"))
    }

    fn bad(why: impl std::fmt::Display) -> Self {
        Self(format!("Error (400): {why}"))
    }
}

impl From<CoreError> for No {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::Invalid { text } | CoreError::Setup { text } => Self::bad(text),
            CoreError::Conflict { text } => Self::conflict(text),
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

    /// `None`: the field is not there. `Some(None)`: it is null.
    fn nullable(&self, key: &str) -> Option<Option<&str>> {
        self.0.get(key).map(Value::as_str)
    }

    /// Without the spaces at both ends. An empty one is an error.
    fn line(&self, key: &str) -> Result<Option<&str>, No> {
        match self.text(key).map(js::trim) {
            Some("") => Err(No::bad(format!("{key} is empty"))),
            text => Ok(text),
        }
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

/// One page of a list that is here with all its items.
fn page_of(cut: Cut, all: Vec<Value>) -> Value {
    let total = all.len() as i64;
    let all = all.into_iter().skip(cut.offset.max(0) as usize);
    page(cut, (all.take(cut.limit as usize).collect(), total))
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

    async fn run_tool(self: &Arc<Self>, name: &str, args: &Args, agent: &str) -> Result<Value, No> {
        match name {
            "list_meetings" => self.list_meetings(args),
            "get_meeting" => self.get_meeting(args),
            "update_meeting" => self.update_meeting(args),
            "set_calendar_link" => self.set_calendar_link(args),
            "set_attendees" => self.set_attendees(args),
            "list_tags" => self.list_tags(args),
            "set_meeting_tags" => self.set_meeting_tags(args),
            "move_meetings" => self.move_meetings(args),
            "delete_meeting" => self.remove_meeting(args).await,
            "get_live_transcript" => self.get_live_transcript(),
            "get_transcript" => self.get_transcript(args),
            "set_enhanced_segments" => self.set_enhanced_segments(args),
            "update_speaker" => self.update_speaker(args),
            "get_summary_versions" => self.get_summary_versions(args),
            "set_summary" => self.set_summary(args, agent),
            "start_meeting_job" => self.start_meeting_job(args).await,
            "cancel_meeting_job" => self.cancel_job(args),
            "search_meetings" => self.search_tool(args).await,
            "list_ask_threads" => self.list_ask_threads(args),
            "get_ask_thread" => self.get_ask_thread(args),
            "rename_ask_thread" => self.rename_thread(args),
            "delete_ask_thread" => self.delete_thread(args),
            "list_jobs" => self.list_jobs(),
            "list_settings" => self.list_settings(),
            "set_setting" => self.change_setting(args),
            "get_app_settings" => self.app_settings(args, false),
            "set_app_settings" => self.app_settings(args, true),
            "list_models" => self.list_models(),
            "download_model" => self.start_download(args),
            "get_download_status" => self.get_download_status(args),
            "list_folders" => self.list_folders(args),
            "create_folder" => self.create_folder(args),
            "update_folder" => self.update_folder(args),
            "delete_folder" => self.delete_folder(args),
            "get_folder_overview" => self.get_folder_overview(args),
            "set_action_item_done" => self.set_action_item_done(args),
            "get_folder_standing" => self.get_folder_standing(args),
            "set_folder_standing" => self.set_folder_standing(args),
            "list_open_items" => self.list_open_items(args),
            "create_open_item" => self.create_open_item(args, agent),
            "update_open_item" => self.update_open_item(args),
            "add_open_item_mark" => self.add_open_item_mark(args, agent),
            "delete_open_item" => self.delete_open_item(args),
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
