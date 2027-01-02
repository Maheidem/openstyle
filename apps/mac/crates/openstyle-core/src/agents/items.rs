use super::{
    Args, No,
    folders::{Folders, within},
    page_of,
};
use crate::Core;
use openstyle_ask::cites::simple;
use openstyle_db::agents::NewMark;
use openstyle_providers::js;
use serde_json::{Map, Value, json};

/// A shorter quote is in almost each meeting.
const QUOTE: usize = 8;
const AGENT: usize = 200;

fn no_item() -> No {
    No::found("Item not found")
}

fn no_meeting() -> No {
    No::found("Meeting not found")
}

/// An agent can write any name. The Electron app refuses a long one, and then nothing is saved.
fn writer(agent: &str) -> String {
    let name: String = js::trim(agent).chars().take(AGENT).collect();
    format!("agent:{}", if name.is_empty() { "unknown" } else { &name })
}

impl Core {
    /// If the meeting says it, and where: only when one segment has all of it.
    fn find_quote(&self, meeting: &str, quote: &str) -> Result<(bool, Option<i64>), No> {
        let wanted = simple(quote);
        if js::len(&wanted) < QUOTE {
            return Ok((false, None));
        }
        let said = self.db().said_twice(meeting)?;
        for (at, raw, better) in &said {
            let has = |t: &Option<String>| t.as_ref().is_some_and(|t| simple(t).contains(&wanted));
            if has(raw) || has(better) {
                return Ok((true, Some(*at)));
            }
        }
        let all = |better: bool| {
            let text = said.iter().map(|(_, raw, fixed)| {
                let fixed = fixed.as_deref().filter(|_| better);
                fixed.or(raw.as_deref()).unwrap_or_default()
            });
            simple(&text.collect::<Vec<_>>().join(" ")).contains(&wanted)
        };
        Ok((all(false) || all(true), None))
    }

    pub(super) fn list_open_items(&self, args: &Args) -> Result<Value, No> {
        let given = self.all_folders()?.given(args)?;
        let marks = self.db().agent_marks(within(&given), args.text("kind"))?;
        let mut all: Vec<Map<String, Value>> = vec![];
        for mut mark in marks {
            let mark = mark.as_object_mut().expect("a row");
            let mut take = |key: &str| mark.shift_remove(key).unwrap_or_default();
            let [id, kind, text] = ["id", "kind", "text"].map(&mut take);
            mark["quoteOk"] = (mark["quoteOk"] == 1).into();
            if all.last().is_none_or(|i| i["id"] != id) {
                let item = json!({
                    "id": id, "kind": kind, "text": text, "nowStatus": null,
                    "firstDate": mark["date"], "firstMeetingId": mark["meetingId"], "marks": [],
                });
                all.extend(item.as_object().cloned());
            }
            let item = all.last_mut().expect("it is there");
            item["nowStatus"] = mark["status"].clone();
            let marks = item["marks"].as_array_mut().expect("a list");
            marks.push(Value::Object(std::mem::take(mark)));
        }
        let closed =
            |i: &Map<String, Value>| i["nowStatus"] == "done" || i["nowStatus"] == "dropped";
        match args.text("status").unwrap_or("open") {
            "open" => all.retain(|i| !closed(i)),
            "done" => all.retain(closed),
            _ => {}
        }
        // The newest mark first.
        let last = |i: &Map<String, Value>| {
            let marks = i["marks"].as_array();
            marks.and_then(|m| m.last()?["date"].as_i64()).unwrap_or(0)
        };
        let id = |i: &Map<String, Value>| i["id"].as_str().unwrap_or_default().to_string();
        all.sort_by_cached_key(|i| (std::cmp::Reverse(last(i)), id(i)));
        Ok(page_of(
            args.cut(),
            all.into_iter().map(Value::Object).collect(),
        ))
    }

    /// The fields of a mark that the agent gives. `status`: what it says about the item.
    fn with_mark<T>(
        &self,
        args: &Args,
        agent: &str,
        status: &str,
        write: impl FnOnce(&NewMark) -> Result<T, No>,
    ) -> Result<(T, bool), No> {
        let meeting = args.needed("meeting_id");
        let quote = args.line("quote")?.unwrap_or_default();
        let (owner, reason) = (args.line("owner")?, args.line("reason")?);
        let (quote_ok, quote_at) = self.find_quote(meeting, quote)?;
        let writer = writer(agent);
        let mark = NewMark {
            meeting,
            status,
            quote,
            quote_at,
            quote_ok,
            owner,
            reason,
            writer: &writer,
        };
        Ok((write(&mark)?, quote_ok))
    }

    pub(super) fn create_open_item(&self, args: &Args, agent: &str) -> Result<Value, No> {
        let text = args.line("text")?.unwrap_or_default();
        let folder = self.db().folder_of_meeting(args.needed("meeting_id"))?;
        let folder = folder.ok_or_else(no_meeting)?;
        let ((id, mark), quote_ok) = self.with_mark(args, agent, "raised", |mark| {
            Ok(self.db().add_item(args.needed("kind"), text, mark)?)
        })?;
        Ok(json!({
            "id": id,
            "mark_id": mark,
            "folder_id": folder,
            "quote_ok": quote_ok,
            "folder_path": self.all_folders()?.path(folder.as_deref()),
        }))
    }

    pub(super) fn update_open_item(&self, args: &Args) -> Result<Value, No> {
        let (text, kind) = (args.line("text")?, args.text("kind"));
        if text.is_none() && kind.is_none() {
            return Err(No::bad("Provide text or kind"));
        }
        match self.db().change_item(args.needed("item_id"), text, kind)? {
            true => Ok(json!({ "ok": true })),
            false => Err(no_item()),
        }
    }

    pub(super) fn add_open_item_mark(&self, args: &Args, agent: &str) -> Result<Value, No> {
        let item = args.needed("item_id");
        // The input is good before the app looks for the rows.
        for key in ["quote", "owner", "reason"] {
            args.line(key)?;
        }
        let folder = self.db().folder_of_item(item)?.ok_or_else(no_item)?;
        let meeting = self.db().folder_of_meeting(args.needed("meeting_id"))?;
        let meeting = meeting.ok_or_else(no_meeting)?;
        // A folder reads only the marks of its own meetings, and of the folders in it.
        let fits = match (&folder, &meeting) {
            (None, None) => true,
            (Some(folder), Some(meeting)) => {
                let Folders(all) = self.all_folders()?;
                let own = all.iter().find(|f| f.id == *meeting);
                folder == meeting || own.is_some_and(|f| f.parent.as_ref() == Some(folder))
            }
            _ => false,
        };
        if !fits {
            return Err(No::bad("The meeting is not in the folder of this item"));
        }
        let status = args.needed("status");
        let write = |mark: &NewMark| Ok(self.db().add_mark(item, mark)?);
        let (id, quote_ok) = self.with_mark(args, agent, status, write)?;
        Ok(json!({ "id": id, "quote_ok": quote_ok }))
    }

    pub(super) fn delete_open_item(&self, args: &Args) -> Result<Value, No> {
        match self.db().delete_item(args.needed("item_id"))? {
            true => Ok(json!({ "ok": true })),
            false => Err(no_item()),
        }
    }
}
