use super::{Args, No, page_of};
use crate::{Core, overview};
use openstyle_db::library::{Folder, FolderChange, Stage, Within};
use openstyle_meetings::{standing, tracks::now_ms};
use openstyle_model::{FolderItem, ItemMeeting};
use serde_json::{Value, json};

/// All folders, to find one by its path and to give the path of each one.
pub(super) struct Folders(pub Vec<Folder>);

impl Folders {
    fn find(&self, id: &str) -> Option<&Folder> {
        self.0.iter().find(|f| f.id == id)
    }

    /// `Parent/Child`, or the name of a folder at the top.
    pub fn path(&self, id: Option<&str>) -> Option<String> {
        let own = self.find(id?)?;
        let parent = own.parent.as_deref().and_then(|p| self.find(p));
        Some(match parent {
            Some(parent) => format!("{}/{}", parent.name, own.name),
            None => own.name.clone(),
        })
    }

    pub fn id_at(&self, path: &str) -> Result<String, No> {
        let parts: Vec<_> = path.split('/').map(str::trim).collect();
        if parts.len() > 2 || parts.contains(&"") {
            return Err(No(format!(
                "Bad folder path \"{path}\". Use \"Parent\" or \"Parent/Child\" (folders have 2 levels)."
            )));
        }
        let mut at: Option<String> = None;
        for part in parts {
            let name = part.to_lowercase();
            let fits = |f: &&Folder| f.parent == at && f.name.to_lowercase() == name;
            let found: Vec<_> = self.0.iter().filter(fits).collect();
            at = match found[..] {
                [] => {
                    return Err(No::found(&format!(
                        "no folder at path \"{path}\". Call list_folders for the paths."
                    )));
                }
                [one] => Some(one.id.clone()),
                _ => {
                    return Err(No(format!(
                        "The folder path \"{path}\" matches {} folders. Give folder_id (from list_folders).",
                        found.len()
                    )));
                }
            };
        }
        Ok(at.unwrap_or_default())
    }

    /// An id, or a path when no folder has this id.
    fn id_of(&self, text: &str) -> Result<String, No> {
        match self.find(text) {
            Some(folder) => Ok(folder.id.clone()),
            None => self.id_at(text),
        }
    }

    /// The folder that the input names, if it names one.
    pub fn given(&self, args: &Args) -> Result<Option<String>, No> {
        match (args.text("folder_id"), args.text("path")) {
            (Some(_), Some(_)) => Err(No("Give folder_id or path, not both.".into())),
            (Some(id), None) => Ok(Some(id.into())),
            (None, Some(path)) => self.id_at(path).map(Some),
            (None, None) => Ok(None),
        }
    }

    /// The folder that a tool needs.
    fn needed(&self, args: &Args) -> Result<&Folder, No> {
        let id = self.given(args)?;
        let id = id.ok_or_else(|| No("Give folder_id or path.".into()))?;
        self.find(&id).ok_or_else(no_folder)
    }
}

/// The meetings of a folder as a filter of a list. `none`: those without a folder.
pub(super) fn within(given: &Option<String>) -> Within<'_> {
    match given.as_deref() {
        None => Within::All,
        Some("none") => Within::NoFolder,
        Some(id) => Within::Folder(id),
    }
}

pub(super) fn no_folder() -> No {
    No::found("Folder not found")
}

/// The sentences for a person say what the person sees. An agent gets those of the old tools.
fn for_agent(error: openstyle_db::Error) -> No {
    use openstyle_db::Error::{Exists, Invalid};
    match error {
        Exists(_) => No::conflict("A folder with this name exists"),
        Invalid("This folder is not there any more.") => no_folder(),
        Invalid("Folders can have only 2 levels.") => {
            No::conflict("Folders can have only 2 levels")
        }
        Invalid("Move or delete the folders in this folder first.") => {
            No::conflict("Move or delete the child folders before you delete this folder")
        }
        Invalid("Move the meetings before you delete this folder.") => {
            No::conflict("Move the meetings before you delete this folder")
        }
        other => other.into(),
    }
}

fn sources(all: &[ItemMeeting]) -> Value {
    let one = |m: &ItemMeeting| json!({ "meeting_id": m.id, "title": m.title, "started_at": m.started_at });
    all.iter().map(one).collect()
}

fn items(all: &[FolderItem]) -> Value {
    let one =
        |i: &FolderItem| json!({ "key": i.key, "text": i.text, "sources": sources(&i.meetings) });
    all.iter().map(one).collect()
}

impl Core {
    pub(super) fn all_folders(&self) -> Result<Folders, No> {
        Ok(Folders(self.db().folders()?))
    }

    /// For each stage how many meetings need it: those that can run it now, and those that cannot.
    fn stages(&self, folder: &str) -> Result<Value, No> {
        let db = self.db();
        let has_model = db.default_model("llm")?.is_some();
        let count = |stage| -> Result<Value, No> {
            let (all, no_sound) = db.count_needing(folder, stage)?;
            let blocked = match stage {
                Stage::Transcribe => no_sound,
                _ if has_model => 0,
                _ => all,
            };
            Ok(json!({ "ready": all - blocked, "blocked": blocked }))
        };
        Ok(json!({
            "transcribe": count(Stage::Transcribe)?,
            "summarize": count(Stage::Summarize)?,
            "enhance": count(Stage::Enhance)?,
            "title": count(Stage::Title)?,
        }))
    }

    /// `stages`: the name of the field with the counts. The old tools have two.
    fn folder_row(&self, all: &Folders, f: &Folder, stages: &str) -> Result<Value, No> {
        let (created, updated) = self.db().folder_times(&f.id)?;
        Ok(json!({
            "id": f.id,
            "name": f.name,
            "description": f.description,
            "color": f.color,
            "parent_id": f.parent,
            "child_count": f.folders,
            "created_at": created,
            "updated_at": updated,
            "meeting_count": f.meetings,
            "first_meeting_at": f.first_at,
            "last_meeting_at": f.last_at,
            "total_duration_ms": f.duration_ms,
            stages: self.stages(&f.id)?,
            "path": all.path(Some(&f.id)),
        }))
    }

    fn folder_answer(&self, id: &str) -> Result<Value, No> {
        let all = self.all_folders()?;
        self.folder_row(&all, all.find(id).ok_or_else(no_folder)?, "stage_counts")
    }

    pub(super) fn list_folders(&self, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let rows = all.0.iter().map(|f| self.folder_row(&all, f, "need_stage"));
        Ok(page_of(args.cut(), rows.collect::<Result<_, _>>()?))
    }

    pub(super) fn create_folder(&self, args: &Args) -> Result<Value, No> {
        let parent = args.text("parent").map(|p| self.all_folders()?.id_of(p));
        let parent = parent.transpose()?;
        let (name, parent) = (args.needed("name"), parent.as_deref());
        let (description, color) = (args.text("description"), args.text("color"));
        let id = self.db().add_folder(name, description, color, parent);
        self.folder_answer(&id.map_err(for_agent)?)
    }

    pub(super) fn update_folder(&self, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let id = all.needed(args)?.id.clone();
        let parent = match args.nullable("parent") {
            None => None,
            Some(text) => match text.filter(|t| !t.trim().is_empty()) {
                None => Some(None),
                Some(text) => Some(Some(all.id_of(text)?)),
            },
        };
        let new = FolderChange {
            name: args.text("name"),
            description: args.nullable("description"),
            color: args.nullable("color"),
            parent: parent.as_ref().map(Option::as_deref),
        };
        if let (None, None, None, None) = (new.name, new.description, new.color, new.parent) {
            return Err(No::bad("Give a name, description, color or parent"));
        }
        self.db().change_folder(&id, new).map_err(for_agent)?;
        self.folder_answer(&id)
    }

    pub(super) fn delete_folder(&self, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let id = &all.needed(args)?.id;
        self.db().delete_folder(id).map_err(for_agent)?;
        Ok(json!({ "ok": true }))
    }

    pub(super) fn get_folder_overview(&self, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let own = all.needed(args)?;
        let (view, rows) = (self.folder_overview(&own.id)?, self.folder(&own.id)?);
        let [decisions, questions] = rows.raw_counts();
        let moment = |m: &openstyle_model::FolderMoment| {
            json!({
                "meeting_id": m.meeting.id,
                "title": m.meeting.title,
                "started_at": m.meeting.started_at,
                "duration_ms": m.duration_ms,
                "gist": m.text,
            })
        };
        let task = |i: &FolderItem| {
            json!({
                "key": i.key,
                "text": i.text,
                "owner": i.owner,
                "due": i.due,
                "done": i.done,
                "sources": sources(&i.meetings),
            })
        };
        let count = |c: &openstyle_model::FolderCount| json!({ "name": c.name, "meeting_count": c.meetings });
        Ok(json!({
            "folder": {
                "id": own.id,
                "name": own.name,
                "description": own.description,
                "color": own.color,
                "path": all.path(Some(&own.id)),
            },
            "counts": {
                "meetings": own.meetings,
                "total_duration_ms": own.duration_ms,
                "first_meeting_at": own.first_at,
                "last_meeting_at": own.last_at,
                "need_stage": self.stages(&own.id)?,
                "with_summary": view.summarized,
            },
            "timeline": view.moments.iter().map(moment).collect::<Vec<_>>(),
            "decisions": items(&view.decisions),
            "action_items": view.tasks.iter().map(task).collect::<Vec<_>>(),
            "open_questions": items(&view.questions),
            "people": view.people.iter().map(count).collect::<Vec<_>>(),
            "tags": view.tags.iter().map(count).collect::<Vec<_>>(),
            "last_activity": self.db().last_activity(&own.id)?,
            "curated": {
                "active": view.curated,
                "generated_at": rows.standing.as_ref().map(|s| s.at),
                "stale": rows.standing.as_ref().is_some_and(|s| rows.is_old(s)),
                "raw_counts": { "decisions": decisions, "open_questions": questions },
            },
        }))
    }

    pub(super) fn set_action_item_done(&self, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let (key, done) = (args.needed("key").to_string(), args.0["done"] == true);
        let id = &all.needed(args)?.id;
        let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        if key.len() != 16 || !key.bytes().all(hex) {
            return Err(No::bad("Invalid request"));
        }
        match self.finish_task(id, &key, done)? {
            true => Ok(json!({ "key": key, "done": done })),
            false => Err(No::found("Action item not found")),
        }
    }

    pub(super) fn get_folder_standing(&self, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let rows = self.folder(&all.needed(args)?.id)?;
        let saved = rows.standing.as_ref();
        let shown = |s| {
            overview::points(s)
                .iter()
                .map(|p| standing::shown(p))
                .collect()
        };
        let written = saved.map(|s| -> (Vec<String>, _) { (shown(s), s) });
        let written = written.filter(|(points, _)| !points.is_empty());
        let standing = written.map(|(points, s)| {
            json!({ "bullets": points, "generated_at": s.at, "stale": rows.is_old(s) })
        });
        Ok(json!({ "standing": standing, "can_generate": rows.input().is_some() }))
    }

    pub(super) fn set_folder_standing(&self, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let id = &all.needed(args)?.id;
        let given = args.0["bullets"].as_array().into_iter().flatten();
        let points = standing::points(given.filter_map(Value::as_str));
        if points.is_empty() {
            return Err(No::bad("Give at least one bullet with text"));
        }
        let rows = self.folder(id)?;
        let hash = rows.input().map(|i| i.hash).unwrap_or_default();
        let (old, now) = (rows.standing, now_ms());
        let is_old = hash.is_empty();
        let (decisions, questions) = old.map_or((None, None), |s| (s.decisions, s.questions));
        let new = openstyle_db::overview::Standing {
            input_hash: hash,
            points: json!(points).to_string(),
            decisions,
            questions,
            at: now,
        };
        self.db().save_standing(id, &new).map_err(for_agent)?;
        Ok(json!({ "bullets": points, "generated_at": now, "stale": is_old }))
    }
}
