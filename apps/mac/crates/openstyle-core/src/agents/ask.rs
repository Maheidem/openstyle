use super::{Args, No, page_of};
use crate::{Core, OpenstyleCore, ask::engine::read, search::SHOWN};
use openstyle_db::threads::Thread;
use openstyle_model::{CoreError, MeetingsIn, SearchPlace};
use openstyle_providers::js;
use serde_json::{Value, json};
use std::sync::Arc;

fn row(t: &Thread) -> Value {
    json!({
        "id": t.id, "meeting_id": t.meeting, "folder_id": t.folder, "title": t.title,
        "created_at": t.created_at, "updated_at": t.updated_at,
    })
}

/// A column with JSON. It is good: `read` leaves out the others.
fn parsed(text: &Option<String>, none: Value) -> Value {
    let text = text.as_deref().and_then(|t| serde_json::from_str(t).ok());
    text.unwrap_or(none)
}

impl Core {
    fn thread(&self, args: &Args) -> Result<Thread, No> {
        let found = self.db().thread(args.needed("thread_id"));
        found.map_err(|_| No::found("Not found"))
    }

    pub(super) fn list_ask_threads(&self, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let folder = all.given(args)?;
        let meeting = args.text("meeting_id");
        let folder = folder.as_deref().filter(|_| meeting.is_none());
        let rows = self.db().threads(meeting, folder)?;
        let one = |t: &Thread| {
            let mut out = row(t);
            out["folder_path"] = json!(all.path(t.folder.as_deref()));
            out
        };
        Ok(page_of(args.cut(), rows.iter().map(one).collect()))
    }

    pub(super) fn get_ask_thread(&self, args: &Args) -> Result<Value, No> {
        let runs = self.turns.runs(args.needed("thread_id")); // first: an answer that ends now is in the rows then
        let own = self.thread(args)?;
        let mut thread = row(&own);
        thread["folder_path"] = json!(self.all_folders()?.path(own.folder.as_deref()));
        let rows = read(self.db().messages(&own.id)?).into_iter();
        let messages = rows.map(|(m, ..)| {
            json!({
                "id": m.id, "thread_id": m.thread, "role": if m.is_user { "user" } else { "assistant" },
                "content": m.content, "blocks": parsed(&m.blocks, json!([])), "cites": parsed(&m.cites, json!([])),
                "trace": parsed(&m.trace, Value::Null), "model_id": m.model, "provider": m.provider, "ms": m.ms,
                "created_at": m.created_at,
            })
        });
        Ok(json!({
            "thread": thread,
            "messages": messages.collect::<Vec<_>>(),
            "pending": runs,
            "progress": null,
            "streaming_text": null,
            "streaming_cites": [],
            "failure": self.turns.failure(&own.id),
        }))
    }

    pub(super) fn rename_thread(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let title = args.line("title")?.unwrap_or_default();
        let id = self.thread(args)?.id;
        OpenstyleCore(self.clone()).rename_ask_thread(id, title.into())?;
        Ok(json!({ "thread": row(&self.thread(args)?) }))
    }

    /// A person can delete it while an answer comes. An agent does not see that, so it waits.
    pub(super) fn delete_thread(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = self.thread(args)?.id;
        if self.turns.runs(&id) {
            return Err(No::conflict("A question is still running"));
        }
        OpenstyleCore(self.clone()).delete_ask_thread(id)?;
        Ok(json!({ "ok": true }))
    }

    pub(super) async fn search_tool(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let within = match all.given(args)?.as_deref() {
            None => MeetingsIn::All,
            Some("none") => MeetingsIn::NoFolder,
            Some(id) => MeetingsIn::Folder { id: id.into() },
        };
        let app = OpenstyleCore(self.clone());
        if app.search_status()?.model.is_none() {
            return Ok(json!({ "status": "off", "reason": "no_model" }));
        }
        let tags = args.0["tags"].as_array().into_iter().flatten();
        let tags = tags.filter_map(|t| t.as_str().map(Into::into)).collect();
        let (text, most) = (args.needed("query"), args.number("k").unwrap_or(10));
        let found = app.search_meetings(text.into(), within, tags, most as u32);
        let found = found.await.map_err(|e| match e {
            CoreError::Setup { text } => No::conflict(text),
            _ => No("Error (503): Search failed".into()),
        })?;
        let hits = found.into_iter().map(|h| {
            let (kind, start, end) = match h.place {
                SearchPlace::Transcript { start_ms, end_ms } => {
                    ("transcript", Some(start_ms), Some(end_ms))
                }
                SearchPlace::Summary => ("summary", None, None),
                SearchPlace::Title => ("meta", None, None),
            };
            json!({
                "chunk_id": h.id, "kind": kind, "meeting_id": h.meeting, "meeting_title": h.title,
                "started_at": h.started_at, "folder_id": h.folder, "score": h.score, "start_ms": start, "end_ms": end,
                "snippet": js::first(&h.text, SHOWN), "folder_path": all.path(h.folder.as_deref()),
            })
        });
        Ok(json!({ "status": "ok", "hits": hits.collect::<Vec<_>>() }))
    }
}
