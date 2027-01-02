use super::{Args, No, page};
use crate::Core;
use serde_json::{Value, json};

const TERM: usize = 200;
const NOTE: usize = 2000;
const ENTRIES: usize = 1000;

fn term(text: &str) -> Result<String, No> {
    let text = text.trim();
    match text.encode_utf16().count() {
        0 => Err(No::bad("Term is required")),
        1..=TERM => Ok(text.into()),
        _ => Err(No::bad("Term is too long")),
    }
}

/// An empty note is no note.
fn note(text: &str) -> Result<Option<String>, No> {
    let text = text.trim();
    if text.encode_utf16().count() > NOTE {
        return Err(No::bad("Notes are too long"));
    }
    Ok((!text.is_empty()).then(|| text.into()))
}

impl Core {
    pub(super) fn list_vocabulary(&self, args: &Args) -> Result<Value, No> {
        let (search, cut) = (args.text("search").unwrap_or_default(), args.cut());
        Ok(page(cut, self.db().agent_vocabulary(search, cut)?))
    }

    pub(super) fn add_vocabulary(&self, args: &Args) -> Result<Value, No> {
        let all = args.0["entries"].as_array().map_or(&[][..], Vec::as_slice);
        if all.len() > ENTRIES {
            return Err(No::bad("Too many vocabulary entries"));
        }
        let entry = |e: &Value| {
            let text = |key: &str| e[key].as_str().unwrap_or_default();
            Ok((term(text("term"))?, note(text("notes"))?))
        };
        let new = all.iter().map(entry).collect::<Result<Vec<_>, No>>()?;
        let added = self.db().agent_add_terms(&new)?;
        Ok(json!({ "imported": added, "skipped": new.len() - added }))
    }

    pub(super) fn update_vocabulary(&self, args: &Args) -> Result<Value, No> {
        let id = args.number("vocabulary_id").unwrap_or_default();
        let new = args.text("term").map(term).transpose()?;
        let notes = args.text("notes").map(note).transpose()?;
        let notes = notes.map(Option::unwrap_or_default);
        let db = self.db();
        if db.agent_term(id)?.is_none() {
            return Err(No::found("Not found"));
        }
        db.change_vocabulary(id, new.as_deref(), notes.as_deref())
            .map_err(|e| match e {
                openstyle_db::Error::Invalid(_) => {
                    No("Conflict (409): A vocabulary entry with this term already exists".into())
                }
                e => e.into(),
            })?;
        db.agent_term(id)?.ok_or_else(|| No::found("Not found"))
    }

    pub(super) fn delete_vocabulary(&self, args: &Args) -> Result<Value, No> {
        let id = args.number("vocabulary_id").unwrap_or_default();
        match self.db().remove_vocabulary(&[id])? {
            0 => Err(No::found("No vocabulary entry has this id")),
            gone => Ok(json!({ "deleted": gone })),
        }
    }
}
