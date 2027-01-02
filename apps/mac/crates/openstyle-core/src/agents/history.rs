use super::{Args, No, page};
use crate::Core;
use serde_json::{Value, json};

/// `YYYY-MM-DD`. The Electron app does not look at another text.
fn day(text: &str) -> Option<&str> {
    let shape = |(i, b): (usize, u8)| match i {
        4 | 7 => b == b'-',
        _ => b.is_ascii_digit(),
    };
    (text.len() == 10 && text.bytes().enumerate().all(shape)).then_some(text)
}

impl Core {
    pub(super) fn list_dictations(&self, args: &Args) -> Result<Value, No> {
        let (search, cut) = (args.text("search").unwrap_or_default(), args.cut());
        let [from, to] = ["start_date", "end_date"].map(|key| args.text(key).and_then(day));
        let found = self.db().agent_dictations(search, from, to, cut)?;
        Ok(page(cut, found))
    }

    pub(super) fn get_dictation(&self, args: &Args) -> Result<Value, No> {
        let id = args.number("dictation_id").unwrap_or_default();
        let found = self.db().agent_dictation(id)?;
        found.ok_or_else(|| No::found("Not found"))
    }

    pub(super) fn delete_dictation(&self, args: &Args) -> Result<Value, No> {
        let id = args.number("dictation_id").unwrap_or_default();
        if !self.db().remove_history(id)? {
            return Err(No::found("Not found"));
        }
        Ok(json!({ "ok": true }))
    }
}
