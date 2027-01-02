//! What Ask can change (`actions.ts`): the targets that the model sees, the check of what it proposes, and the change
//! itself after the person said yes.

use super::reader::{self, In};
use crate::{Core, OpenstyleCore, database, transcripts::invalid};
use openstyle_ask::{
    actions::{Action, Folder, Meeting, Proposal, State, Targets, Task, Voice, voice_name, words},
    cites::simple,
};
use openstyle_db::{Db, Error};
use openstyle_meetings::overview::{self, Raw};
use openstyle_model::{AskFolder, CoreError};
use openstyle_providers::{js, re};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

const MEETINGS: usize = 15;
const TASKS: usize = 20;
const FOLDERS: usize = 25;
const VOICES: usize = 12;
/// Tags or meetings in one change.
const ITEMS: usize = 50;

const ALWAYS: &str = "chat_auto_allow_folders";

/// The newest meetings of the scope, those with a word of the question in their title first.
pub(crate) fn targets(db: &Db, scope: &In, question: &str) -> Result<Targets, Error> {
    let folders = db.ask_targets()?;
    let titles: HashMap<&str, &str> = folders.iter().map(|f| (&*f.0, &*f.1)).collect();
    let mut all = Targets::default();
    for (at, (id, title, parent)) in folders.iter().take(FOLDERS).enumerate() {
        let around = parent.as_deref().and_then(|p| titles.get(p));
        all.folders.push(Folder {
            name: format!("F{}", at + 1),
            id: id.clone(),
            title: title.clone(),
            path: around.map_or(title.clone(), |a| format!("{a} / {title}")),
        });
    }
    let words = words(question);
    let hits = |text: &str| {
        let text = simple(text);
        words.iter().filter(|w| text.contains(&***w)).count()
    };
    let mut meetings = vec![];
    for id in reader::meetings(db, scope)?.iter().rev() {
        meetings.extend(db.ask_about(id)?);
    }
    meetings
        .sort_by_cached_key(|m| std::cmp::Reverse(hits(m.title.as_deref().unwrap_or_default())));
    meetings.truncate(MEETINGS);

    for (at, m) in meetings.iter().enumerate() {
        let folder = m.folder.as_deref().and_then(|f| titles.get(f));
        all.meetings.push(Meeting {
            name: format!("M{}", at + 1),
            id: m.id.clone(),
            title: m.title.clone(),
            at: m.at,
            folder: folder.map(|f| (*f).into()),
            tags: db.meeting_tags(&m.id)?,
        });
    }

    // The tasks of each folder, the oldest meeting first, as the folder page joins them.
    let mut oldest: Vec<_> = meetings.iter().zip(&all.meetings).collect();
    oldest.sort_by_key(|(m, _)| (m.at, &m.id));
    let rows: Vec<overview::Meeting> = oldest
        .iter()
        .map(|(m, _)| overview::Meeting {
            id: m.id.clone(),
            title: m.title.clone(),
            started_at: m.at,
            summary: m.summary.clone(),
            ..Default::default()
        })
        .collect();
    let mut of: Vec<(&str, Vec<Raw>)> = vec![];
    for (meeting, (m, _)) in oldest.iter().enumerate() {
        let tasks = overview::read(m.summary.as_deref()).map_or(vec![], |s| s.tasks);
        if tasks.is_empty() {
            continue;
        }
        let Some(folder) = m.folder.as_deref().filter(|f| !f.is_empty()) else {
            all.has_loose_tasks = true;
            continue;
        };
        let raw = tasks.into_iter().map(|(text, owner, due)| Raw {
            text,
            owner,
            due,
            meeting,
        });
        match of.iter_mut().find(|(f, _)| *f == folder) {
            Some((_, all)) => all.extend(raw),
            None => of.push((folder, raw.collect())),
        }
    }
    for (folder, raw) in of {
        let done: HashSet<String> = db.ask_done(Some(folder))?.into_iter().collect();
        for item in overview::group(&raw, &rows, true) {
            if all.tasks.len() == TASKS {
                break;
            }
            let from = item.meetings[0];
            all.tasks.push(Task {
                name: String::new(),
                folder_id: folder.into(),
                key: overview::key(&rows[from].id, &item.text),
                is_done: item.keys.iter().any(|k| done.contains(k)),
                text: item.text,
                owner: item.owner,
                meeting: rows[from].id.clone(),
                title: rows[from].title.clone(),
                of: oldest[from].1.name.clone(),
            });
        }
    }
    all.tasks.sort_by_cached_key(|t| {
        let text = simple(&format!(
            "{} {}",
            t.text,
            t.owner.as_deref().unwrap_or_default()
        ));
        let count = words.iter().filter(|w| text.contains(&***w)).count();
        std::cmp::Reverse(count)
    });
    for (at, t) in all.tasks.iter_mut().enumerate() {
        t.name = format!("A{}", at + 1);
    }

    let most = if matches!(scope, In::Meeting(_)) {
        1
    } else {
        3
    };
    for m in all.meetings.iter().take(most) {
        let named = db.speaker_rows(&m.id)?;
        for label in db.ask_labels(&m.id)? {
            if all.voices.len() == VOICES {
                break;
            }
            let row = named.iter().find(|r| r.label == label);
            let quote = db.ask_quote(&m.id, &label)?.filter(|q| !q.is_empty());
            let quote = quote.map(|q| {
                let q = re!(r"\s+", "").replace_all(&q, |_| " ".into());
                js::first(&q, 80).to_owned()
            });
            all.voices.push(Voice {
                name: format!("SP{}", all.voices.len() + 1),
                meeting: m.id.clone(),
                title: m.title.clone(),
                of: m.name.clone(),
                person: row.and_then(|r| r.name.clone()),
                merged_into: row.and_then(|r| r.merged_into.clone()),
                label,
                quote,
            });
        }
    }
    Ok(all)
}

/// What the model wrote, against the meetings of the scope. An error is for the model.
struct Check<'a> {
    db: &'a Db,
    scope: &'a In,
    targets: &'a Targets,
    allowed: HashSet<String>,
}

const NO_MEETING: &str = "Meeting not found or outside the current scope.";

type Checked<T> = Result<T, String>;

fn fault(e: Error) -> String {
    e.to_string()
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The first value that is there.
fn first<'v>(raw: &'v Value, names: &[&str]) -> &'v Value {
    let mut all = names.iter().map(|n| &raw[n]);
    all.find(|v| !v.is_null()).unwrap_or(&Value::Null)
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(js::trim).filter(|t| !t.is_empty())
}

impl Check<'_> {
    /// By its short name, its id or its title.
    fn meeting(&self, name: &Value) -> Checked<Option<(String, Option<String>)>> {
        let Some(name) = text(name) else {
            return Ok(None);
        };
        let mut all = self.targets.meetings.iter();
        let found = all.find(|m| same(&m.name, name));
        if let Some(m) = found.filter(|m| self.allowed.contains(&m.id)) {
            return Ok(Some((m.id.clone(), m.title.clone())));
        }
        if self.allowed.contains(name) {
            let about = self.db.ask_about(name).map_err(fault)?;
            if let Some(m) = about {
                return Ok(Some((m.id, m.title)));
            }
        }
        let wanted = simple(name);
        let fits = |t: &String| !t.is_empty() && simple(t) == wanted;
        let found = self
            .targets
            .meetings
            .iter()
            .find(|m| m.title.as_ref().is_some_and(fits) && self.allowed.contains(&m.id));
        Ok(found.map(|m| (m.id.clone(), m.title.clone())))
    }

    /// The meeting that the model names. A name that nobody knows is an error, and never the meeting of the scope.
    fn named(&self, raw: &Value) -> Checked<Option<(String, Option<String>)>> {
        match first(raw, &["meeting", "meeting_id"]) {
            Value::Null => Ok(None),
            name => self.known(name).map(Some),
        }
    }

    fn known(&self, name: &Value) -> Checked<(String, Option<String>)> {
        self.meeting(name)?.ok_or_else(|| NO_MEETING.into())
    }

    /// The meeting that the model names, else the one of the scope.
    fn this_meeting(&self, raw: &Value) -> Checked<(String, Option<String>)> {
        match (self.named(raw)?, self.scope) {
            (Some(meeting), _) => Ok(meeting),
            (None, In::Meeting(id)) => self.known(&Value::from(id.as_str())),
            _ => Err(NO_MEETING.into()),
        }
    }

    fn folder(&self, name: &Value) -> Checked<Option<(String, String)>> {
        let Some(name) = text(name) else {
            return Ok(None);
        };
        let all = &self.targets.folders;
        let found = |f: &Folder| (f.id.clone(), f.title.clone());
        if let Some(f) = all.iter().find(|f| same(&f.name, name)) {
            return Ok(Some(found(f)));
        }
        if let Some(title) = self.folder_title(name)? {
            return Ok(Some((name.into(), title)));
        }
        let wanted = simple(name);
        let fits = |f: &&Folder| simple(&f.title) == wanted || simple(&f.path) == wanted;
        Ok(all.iter().find(fits).map(found))
    }

    fn folder_title(&self, id: &str) -> Checked<Option<String>> {
        let all = self.db.ask_targets().map_err(fault)?;
        Ok(all.into_iter().find(|f| f.0 == id).map(|f| f.1))
    }

    fn voice(&self, name: &Value, meeting: Option<&str>) -> Option<&Voice> {
        let name = text(name)?;
        let all = &self.targets.voices;
        if let Some(v) = all.iter().find(|v| same(&v.name, name)) {
            return Some(v);
        }
        let bare = re!(r"^(?:them|speaker|falante)\s+", "i").remove_first(name);
        let wanted = simple(name);
        let mut all = all
            .iter()
            .filter(|v| meeting.is_none_or(|m| v.meeting == m));
        all.find(|v| {
            same(&v.label, name)
                || same(&voice_name(&v.label), name)
                || same(&v.label, js::trim(&bare))
                || v.person.as_ref().is_some_and(|p| simple(p) == wanted)
        })
    }

    /// The folder that "always allow" means: the one of the scope, else the one of the meeting, else the target.
    fn project(
        &self,
        meeting: &str,
        other: Option<(String, Option<String>)>,
    ) -> Checked<(Option<String>, Option<String>)> {
        if let In::Folder(id) = self.scope
            && let Some(title) = self.folder_title(id)?
        {
            return Ok((Some(id.clone()), Some(title)));
        }
        let about = self.db.ask_about(meeting).map_err(fault)?;
        if let Some(id) = about.and_then(|a| a.folder).filter(|f| !f.is_empty()) {
            let title = self.folder_title(&id)?;
            return Ok((Some(id), title));
        }
        Ok(other.map_or((None, None), |(id, title)| (Some(id), title)))
    }

    fn action(&self, raw: &Value) -> Checked<Proposal> {
        if !raw.is_object() {
            return Err("Action payload must be an object.".into());
        }
        let tags = |name: &str| {
            let mut all: Vec<String> = vec![];
            for tag in raw[name].as_array().into_iter().flatten().take(ITEMS) {
                let tag = js::words(&tag.as_str().unwrap_or_default().to_lowercase()).join(" ");
                if (1..=40).contains(&js::len(&tag)) && !all.contains(&tag) {
                    all.push(tag);
                }
            }
            all
        };
        let mut other = None;
        let action = match text(&raw["type"]).unwrap_or_default() {
            "set_action_item_done" => {
                let name = text(first(raw, &["item", "item_key", "alias"]))
                    .ok_or("Missing action item reference (e.g. A1).")?;
                let all = &self.targets.tasks;
                let task = all.iter().find(|t| same(&t.name, name));
                let task = task
                    .or_else(|| all.iter().find(|t| t.key == name))
                    .filter(|t| self.allowed.contains(&t.meeting))
                    .ok_or_else(|| {
                        format!("Action item \"{name}\" not found or cannot be toggled here.")
                    })?;
                if self.named(raw)?.is_some_and(|m| m.0 != task.meeting) {
                    return Err(format!("Action item \"{name}\" is not in that meeting."));
                }
                other = Some((task.folder_id.clone(), None));
                Action::SetActionItemDone {
                    folder_id: task.folder_id.clone(),
                    item_key: task.key.clone(),
                    task: task.text.clone(),
                    done: raw["done"].as_bool().unwrap_or(true),
                    meeting_id: task.meeting.clone(),
                    meeting_title: task.title.clone(),
                }
            }
            "set_meeting_tags" => {
                let (meeting_id, meeting_title) = self.this_meeting(raw)?;
                let (add, remove) = (tags("add"), tags("remove"));
                if add.is_empty() && remove.is_empty() {
                    return Err("Specify at least one tag to add or remove.".into());
                }
                Action::SetMeetingTags {
                    meeting_id,
                    meeting_title,
                    add,
                    remove,
                }
            }
            "move_meeting" => {
                let own = match self.scope {
                    In::Meeting(id) => vec![Value::from(id.as_str())],
                    _ => vec![],
                };
                // Also a null: the model named something, and it is not the meeting of the scope.
                let one = raw.get("meeting").or_else(|| raw.get("meeting_id"));
                let names = raw["meetings"].as_array().cloned();
                let names = names.or_else(|| one.map(|m| vec![m.clone()]));
                let names = names.unwrap_or(own);
                if names.len() > ITEMS {
                    return Err(format!("At most {ITEMS} meetings at once."));
                }
                let (mut meeting_ids, mut meeting_titles) = (vec![], vec![]);
                let mut is_whole = true;
                for name in names {
                    let Some((id, title)) = self.meeting(&name)? else {
                        is_whole = false;
                        continue;
                    };
                    if !meeting_ids.contains(&id) {
                        meeting_ids.push(id);
                        meeting_titles.push(title.unwrap_or("Untitled".into()));
                    }
                }
                if meeting_ids.is_empty() {
                    return Err("No valid meetings in scope found to move.".into());
                }
                // A part of what the model means is another change.
                if !is_whole {
                    return Err(NO_MEETING.into());
                }
                let new = text(&raw["create_folder"]).or_else(|| text(&raw["create_folder_name"]));
                let out = |name: &str| raw.get(name).is_some_and(Value::is_null);
                let (mut folder_id, mut folder_name, mut create_folder_name) = (None, None, None);
                if let Some(new) = new {
                    // As the app allows it for each other new folder.
                    if new.contains('/') || js::len(new) > 60 {
                        return Err(
                            "New folder name must not contain \"/\" and must be <= 60 chars."
                                .into(),
                        );
                    }
                    match self.folder(&new.into())? {
                        Some((id, title)) => (folder_id, folder_name) = (Some(id), Some(title)),
                        None => {
                            folder_name = Some(new.into());
                            create_folder_name = Some(new.into());
                        }
                    }
                } else if !(out("folder")
                    || out("folder_id")
                    || matches!(raw["folder"].as_str(), Some("null" | "unfiled")))
                {
                    let found = self.folder(first(raw, &["folder", "folder_id"]))?;
                    let (id, title) = found
                        .ok_or("Target folder not found (use F# or provide create_folder).")?;
                    (folder_id, folder_name) = (Some(id), Some(title));
                }
                other = folder_id.clone().map(|id| (id, folder_name.clone()));
                Action::MoveMeeting {
                    meeting_ids,
                    meeting_titles,
                    folder_id,
                    folder_name,
                    create_folder_name,
                }
            }
            "rename_meeting" => {
                let (meeting_id, current_title) = self.this_meeting(raw)?;
                let title = text(first(raw, &["title", "new_title"])).unwrap_or_default();
                if title.is_empty() || js::len(title) > 512 {
                    return Err("New meeting title must be 1..512 chars.".into());
                }
                Action::RenameMeeting {
                    meeting_id,
                    current_title,
                    new_title: title.into(),
                }
            }
            "rename_speaker" => {
                let meeting = self.named(raw)?;
                let meeting = meeting.as_ref().map(|m| &*m.0);
                let voice = self
                    .voice(first(raw, &["speaker", "speaker_label"]), meeting)
                    .filter(|v| self.allowed.contains(&v.meeting))
                    .filter(|v| meeting.is_none_or(|m| v.meeting == m))
                    .ok_or("Speaker not found or outside the current scope.")?;
                let name = text(first(raw, &["name", "display_name"]));
                // As the app allows it for each other name.
                if name.is_some_and(|n| js::len(n) > 80) {
                    return Err("Speaker name must be <= 80 chars.".into());
                }
                let into = first(raw, &["merge_into", "merged_into"]);
                let into = match text(into) {
                    None => None,
                    Some(_) => {
                        let into = self.voice(into, Some(&voice.meeting));
                        let into = into
                            .filter(|i| i.meeting == voice.meeting)
                            .ok_or("Merge target speaker not found in the same meeting.")?;
                        if into.label == voice.label {
                            return Err("A speaker cannot merge into itself.".into());
                        }
                        Some(into)
                    }
                };
                if name.is_none() && into.is_none() {
                    return Err("Specify name and/or merge_into for the speaker.".into());
                }
                Action::RenameSpeaker {
                    meeting_id: voice.meeting.clone(),
                    meeting_title: voice.title.clone(),
                    speaker_label: voice.label.clone(),
                    current_name: voice.person.clone(),
                    display_name: name.map(Into::into),
                    merged_into: into.map(|i| i.label.clone()),
                    merged_into_name: into.map(|i| i.person.clone().unwrap_or(i.label.clone())),
                }
            }
            kind => {
                let kind = if kind.is_empty() { "unknown" } else { kind };
                return Err(format!("Unsupported action type \"{kind}\"."));
            }
        };
        let (id, name) = self.project(&action.meetings()[0], other)?;
        Ok(Proposal {
            id: self.db.new_meeting_id().map_err(fault)?,
            summary: action.summary(),
            action,
            status: State::Pending,
            auto_applied: None,
            error: None,
            project_folder_id: id,
            project_folder_name: name,
        })
    }
}

/// `raw`: as the model wrote it. An error says to the model what is wrong.
pub(crate) fn proposal(
    db: &Db,
    scope: &In,
    targets: &Targets,
    raw: &Value,
) -> Result<Proposal, String> {
    let allowed = reader::meetings(db, scope).map_err(fault)?;
    let check = Check {
        db,
        scope,
        targets,
        allowed: allowed.into_iter().collect(),
    };
    check.action(raw)
}

fn always(db: &Db) -> Result<Vec<String>, Error> {
    let all = db.setting(ALWAYS)?;
    let all: Option<Vec<Value>> = all.and_then(|a| serde_json::from_str(&a).ok());
    let all = all.unwrap_or_default().into_iter();
    Ok(all
        .filter_map(|v| v.as_str().filter(|t| !t.is_empty()).map(Into::into))
        .collect())
}

/// The person always allows the changes of Ask in this folder, or in the one around it.
pub(crate) fn is_allowed(db: &Db, folder: Option<&str>) -> Result<bool, Error> {
    let Some(folder) = folder.filter(|f| !f.is_empty()) else {
        return Ok(false);
    };
    // A folder that is gone allows nothing, also when its id is still in the setting.
    let Some(own) = db.ask_targets()?.into_iter().find(|f| f.0 == folder) else {
        return Ok(false);
    };
    let all = always(db)?;
    Ok(all.contains(&own.0) || own.2.is_some_and(|around| all.contains(&around)))
}

/// Ask makes this change without a question: the person always allows changes where each of its meetings is now, and
/// where they go.
pub(crate) fn may_apply(db: &Db, p: &Proposal) -> Result<bool, Error> {
    if !is_allowed(db, p.project_folder_id.as_deref())? {
        return Ok(false);
    }
    for id in p.action.meetings() {
        let folder = db.ask_about(id)?.and_then(|m| m.folder);
        if !is_allowed(db, folder.as_deref())? {
            return Ok(false);
        }
    }
    match &p.action {
        // A new folder and "no folder" are in no folder that the person allowed.
        Action::MoveMeeting { folder_id, .. } => is_allowed(db, folder_id.as_deref()),
        _ => Ok(true),
    }
}

pub(crate) fn allow(db: &Db, folder: &str) -> Result<(), CoreError> {
    let folders = db.ask_targets().map_err(database)?;
    if !folders.iter().any(|f| f.0 == folder) {
        return Err(invalid("This folder is not there any more."));
    }
    let mut all = always(db).map_err(database)?;
    if !all.iter().any(|a| a == folder) {
        all.push(folder.into());
        let all = serde_json::to_string(&all).unwrap_or_default();
        db.set_setting(ALWAYS, Some(&all)).map_err(database)?;
    }
    Ok(())
}

/// Without those that are gone.
pub(crate) fn allowed(db: &Db) -> Result<Vec<AskFolder>, Error> {
    let all = always(db)?;
    let folders = db.ask_targets()?.into_iter();
    let folders = folders.filter(|f| all.contains(&f.0));
    Ok(folders
        .map(|(id, name, _)| AskFolder { id, name })
        .collect())
}

pub(crate) fn disallow(db: &Db, folder: &str) -> Result<(), Error> {
    let mut all = always(db)?;
    all.retain(|a| a != folder);
    let all = serde_json::to_string(&all).unwrap_or_default();
    db.set_setting(ALWAYS, Some(&all))
}

impl Core {
    /// A proposal can wait for days. Its meetings must still be in the scope of the conversation.
    pub(crate) fn still_in(&self, scope: &In, action: &Action) -> Result<(), CoreError> {
        let there = reader::meetings(&self.db(), scope).map_err(database)?;
        for id in action.meetings() {
            self.row(id)?;
            if !there.contains(id) {
                return Err(invalid(
                    "This meeting is not in the folder of this conversation any more.",
                ));
            }
        }
        Ok(())
    }

    /// Makes the change, by the same way as the pages of the app.
    pub(crate) fn apply(self: &Arc<Self>, action: &Action) -> Result<(), CoreError> {
        for id in action.meetings() {
            if !self.jobs.is_free(id) {
                return Err(invalid(
                    "Openstyle works on this meeting now. Try again in a moment.",
                ));
            }
            self.row(id)?;
        }
        let app = OpenstyleCore(self.clone());
        match action.clone() {
            Action::SetActionItemDone {
                folder_id,
                item_key,
                done,
                ..
            } => app.finish_folder_task(folder_id, item_key, done),
            Action::SetMeetingTags {
                meeting_id,
                add,
                remove,
                ..
            } => {
                let mut tags = self.db().meeting_tags(&meeting_id).map_err(database)?;
                tags.retain(|t| !remove.contains(t));
                for tag in add {
                    if !tags.contains(&tag) {
                        tags.push(tag);
                    }
                }
                app.set_meeting_tags(meeting_id, tags).map(|_| ())
            }
            Action::MoveMeeting {
                meeting_ids,
                folder_id,
                create_folder_name,
                ..
            } => {
                let Some(name) = create_folder_name else {
                    return app.move_meetings(meeting_ids, folder_id);
                };
                let folders = self.db().ask_targets().map_err(database)?;
                let known = folders.into_iter().find(|(_, n, parent)| {
                    parent.as_deref().is_none_or(str::is_empty) && same(n, js::trim(&name))
                });
                let folder = match known {
                    Some(known) => known.0,
                    None => app.add_meeting_folder(name, None, None, None)?,
                };
                app.move_meetings(meeting_ids, Some(folder))
            }
            Action::RenameMeeting {
                meeting_id,
                new_title,
                ..
            } => app.rename_meeting(meeting_id, new_title),
            Action::RenameSpeaker {
                meeting_id,
                speaker_label,
                display_name,
                merged_into,
                ..
            } => {
                // A new name of a voice that was part of another one: from now on it is a person again.
                let name = display_name.as_deref().map(Some);
                let into = Some(merged_into.as_deref());
                self.change_speaker(&meeting_id, &speaker_label, name, into)?;
                self.search.changed(&meeting_id);
                Ok(())
            }
        }
    }
}

impl OpenstyleCore {
    /// What Ask does with these proposals of a model, for the comparison with the Electron app. `apply`: also makes the
    /// changes.
    pub fn ask_changes(
        &self,
        scope: &Value,
        question: &str,
        raw: &[Value],
        apply: bool,
    ) -> Result<(String, Vec<Value>), CoreError> {
        let scope = In::of(scope)?;
        let targets = targets(&self.0.db(), &scope, question).map_err(database)?;
        let mut all = vec![];
        for raw in raw {
            let found = proposal(&self.0.db(), &scope, &targets, raw);
            all.push(match found {
                Err(text) => Value::from(text),
                Ok(p) if apply => Value::from(self.0.apply(&p.action).is_ok()),
                Ok(p) => serde_json::to_value(p).unwrap_or_default(),
            });
        }
        Ok((targets.text(true), all))
    }
}
