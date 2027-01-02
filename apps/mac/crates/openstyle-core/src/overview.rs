//! What the meetings of a folder say together (`folder-overview.ts`). Each read makes it new from the summaries
//! and from what a model wrote before. No read asks a model.

use crate::{Core, OpenstyleCore, RT, database, transcripts::invalid};
use openstyle_db::overview::{InFolder, Standing};
use openstyle_meetings::{
    overview::{self, GIST, Input, Item, Kind, Marks, Meeting, Raw},
    standing,
    tracks::now_ms,
};
use openstyle_model::*;
use openstyle_providers::js;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const MOMENTS: usize = 100;
const PEOPLE: usize = 30;
/// The newest meetings whose language counts.
const NOTES: usize = 40;

/// All rows of a folder, read at one moment.
pub(crate) struct Folder {
    pub id: String,
    pub name: String,
    description: Option<String>,
    /// This one and those in it.
    scope: Vec<String>,
    rows: Vec<InFolder>,
    /// The same meetings for the rules.
    meetings: Vec<Meeting>,
    marks: Marks,
    pub standing: Option<Standing>,
}

fn gone() -> CoreError {
    invalid("This folder is not there any more.")
}

fn kind(kind: FolderItemKind) -> Kind {
    match kind {
        FolderItemKind::Decision => Kind::Decision,
        FolderItemKind::Question => Kind::Question,
    }
}

/// What is written about the folder, one line each.
pub(crate) fn points(saved: &Standing) -> Vec<String> {
    let all: Vec<String> = serde_json::from_str(&saved.points).unwrap_or_default();
    standing::points(all.iter().map(String::as_str))
}

impl Folder {
    pub fn input(&self) -> Option<Input> {
        let language = overview::main_language(self.newest());
        overview::input(
            &self.meetings,
            &self.marks,
            self.description.as_deref(),
            language,
        )
    }

    pub fn meeting_id(&self, at: usize) -> &str {
        &self.meetings[at].id
    }

    /// The newest ones with a summary. At the same time, those with the smaller id first, as in the Electron app.
    fn newest(&self) -> impl Iterator<Item = &Meeting> {
        let all = self.meetings.iter().zip(&self.rows);
        let mut all: Vec<_> = all.filter(|(_, r)| r.has_summary).collect();
        all.sort_by_key(|(_, r)| std::cmp::Reverse(r.at));
        all.into_iter().map(|(m, _)| m).take(NOTES)
    }

    /// One line about each meeting, and the language of most of them.
    pub fn notes(&self) -> (Vec<String>, Option<String>) {
        let notes = self.newest().filter_map(overview::note).collect();
        (notes, overview::main_language(self.newest()))
    }

    fn meeting(&self, at: usize) -> ItemMeeting {
        let m = &self.meetings[at];
        ItemMeeting {
            id: m.id.clone(),
            title: m.title.clone(),
            started_at: m.started_at,
        }
    }

    fn item(&self, item: Item) -> FolderItem {
        FolderItem {
            done: self.marks.is_done(&item),
            meetings: item.meetings.iter().map(|m| self.meeting(*m)).collect(),
            key: item.keys.into_iter().next().expect("each item has one"),
            text: item.text,
            owner: item.owner,
            due: item.due,
        }
    }

    /// Those of the summaries, without what the person took away.
    fn raw(&self, kind: Kind, items: &[Raw]) -> Vec<FolderItem> {
        let all = overview::group(items, &self.meetings, false).into_iter();
        let all = all.filter(|i| !self.marks.is_gone(kind, i));
        all.map(|i| FolderItem {
            done: false,
            ..self.item(i)
        })
        .collect()
    }

    /// Those that a model wrote. `None`: it wrote none yet.
    fn curated(&self, kind: Kind, list: Option<&String>) -> Option<Vec<FolderItem>> {
        let all: Value = serde_json::from_str(list?).ok()?;
        let mut seen = HashSet::new();
        let all = all.as_array()?.iter().filter_map(|entry| {
            let text = entry["text"]
                .as_str()
                .map(js::trim)
                .filter(|t| !t.is_empty())?;
            let mut meetings: Vec<usize> = vec![];
            for id in entry["source_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let found = self.meetings.iter().position(|m| m.id == id);
                meetings.extend(found.filter(|m| !meetings.contains(m)));
            }
            meetings.sort_by_key(|m| std::cmp::Reverse(self.meetings[*m].started_at.unwrap_or(0)));
            let key = overview::curated_key(kind, text);
            // A meeting can be gone or in another folder now.
            let good = !meetings.is_empty()
                && !self.marks.gone(kind).contains(&key)
                && seen.insert(key.clone());
            good.then(|| FolderItem {
                key,
                text: standing::shown(text),
                owner: None,
                due: None,
                done: false,
                meetings: meetings.iter().map(|m| self.meeting(*m)).collect(),
            })
        });
        Some(all.collect())
    }

    /// Something changed after a model or a person wrote about the folder.
    pub fn is_old(&self, saved: &Standing) -> bool {
        self.input().is_none_or(|i| i.hash != saved.input_hash)
    }

    /// How many decisions and questions the summaries have, without what the person took away.
    pub fn raw_counts(&self) -> [usize; 2] {
        let (decisions, _, questions) = overview::collect(&self.meetings);
        [(Kind::Decision, decisions), (Kind::Question, questions)]
            .map(|(kind, items)| self.raw(kind, &items).len())
    }

    /// Each key with the folder of its own meeting.
    fn marks_of(&self, item: &Item, items: &[Raw]) -> Vec<(String, String)> {
        let of: HashMap<String, &String> = items
            .iter()
            .map(|i| {
                (
                    overview::key(&self.meetings[i.meeting].id, &i.text),
                    &self.rows[i.meeting].folder,
                )
            })
            .collect();
        let folder = |key: &String| of.get(key).map_or(&self.id, |f| *f).clone();
        item.keys.iter().map(|k| (folder(k), k.clone())).collect()
    }

    fn people(&self, speakers: Vec<(String, String)>) -> Vec<FolderCount> {
        let guests = self.rows.iter().flat_map(|r| {
            let all: Value = r
                .guests
                .as_deref()
                .and_then(|g| serde_json::from_str(g).ok())
                .unwrap_or_default();
            let names = all
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|g| {
                    let text = |name: &str| {
                        g[name]
                            .as_str()
                            .map(js::trim)
                            .filter(|t| !t.is_empty())
                            .map(str::to_owned)
                    };
                    text("name").or_else(|| text("email"))
                });
            names.map(|n| (r.id.clone(), n)).collect::<Vec<_>>()
        });
        let mut seen = HashSet::new();
        let mut all: Vec<(String, FolderCount)> = vec![];
        // By meeting, in the order in which each one first had a name.
        let mut by_meeting: Vec<(String, Vec<String>)> = vec![];
        for (meeting, name) in speakers.into_iter().chain(guests) {
            let name = js::trim(&name).to_owned();
            if name.is_empty() || !seen.insert((meeting.clone(), name.to_lowercase())) {
                continue;
            }
            match by_meeting.iter_mut().find(|(m, _)| *m == meeting) {
                Some((_, names)) => names.push(name),
                None => by_meeting.push((meeting, vec![name])),
            }
        }
        for name in by_meeting.into_iter().flat_map(|(_, names)| names) {
            match all.iter_mut().find(|(k, _)| *k == name.to_lowercase()) {
                Some((_, count)) => count.meetings += 1,
                None => all.push((name.to_lowercase(), FolderCount { name, meetings: 1 })),
            }
        }
        // As `localeCompare`: É is next to E.
        let order = icu_collator::Collator::try_new(Default::default(), Default::default());
        let order = order.expect("its data is in the program");
        all.sort_by(|(_, x), (_, y)| {
            y.meetings
                .cmp(&x.meetings)
                .then_with(|| order.compare(&x.name, &y.name))
        });
        all.into_iter().take(PEOPLE).map(|(_, c)| c).collect()
    }
}

impl Core {
    pub(crate) fn folder(&self, id: &str) -> Result<Folder, CoreError> {
        let db = self.db();
        let own = db
            .folders()
            .map_err(database)?
            .into_iter()
            .find(|f| f.id == id);
        let own = own.ok_or_else(gone)?;
        let scope = db
            .folder_with_inner(id)
            .map_err(database)?
            .ok_or_else(gone)?;
        let rows = db.meetings_of(&scope).map_err(database)?;
        let set = |keys: Vec<String>| keys.into_iter().collect::<HashSet<_>>();
        let marks = Marks {
            done: set(db.done_items(&scope).map_err(database)?),
            decisions: set(db
                .gone_items(&scope, Kind::Decision.name())
                .map_err(database)?),
            questions: set(db
                .gone_items(&scope, Kind::Question.name())
                .map_err(database)?),
        };
        let standing = db.standing(id).map_err(database)?;
        let meetings = rows.iter().map(|r| Meeting {
            id: r.id.clone(),
            title: r.title.clone(),
            started_at: r.started_at,
            language: r.language.clone(),
            summary: r.summary.clone(),
            markdown: r.markdown.clone(),
        });
        Ok(Folder {
            id: id.into(),
            name: own.name,
            description: own.description,
            scope,
            meetings: meetings.collect(),
            rows,
            marks,
            standing,
        })
    }
}

impl Core {
    pub(crate) fn folder_overview(&self, id: &str) -> Result<FolderOverview, CoreError> {
        let folder = self.folder(id)?;
        let (speakers, tags) = {
            let db = self.db();
            (
                db.speakers_of(&folder.scope).map_err(database)?,
                db.tags_of(&folder.scope).map_err(database)?,
            )
        };
        let (decisions, tasks, questions) = overview::collect(&folder.meetings);
        let input = folder.input();
        let saved = folder.standing.as_ref();
        let written = saved.map(points);
        let written = written.map(|p| p.iter().map(|p| standing::shown(p)).collect::<Vec<_>>());
        let curated = (
            folder.curated(Kind::Decision, saved.and_then(|s| s.decisions.as_ref())),
            folder.curated(Kind::Question, saved.and_then(|s| s.questions.as_ref())),
        );
        let is_curated = curated.0.is_some() && curated.1.is_some();
        let (decisions, questions) = match curated {
            (Some(decisions), Some(questions)) => (decisions, questions),
            _ => (
                folder.raw(Kind::Decision, &decisions),
                folder.raw(Kind::Question, &questions),
            ),
        };
        let filled = |t: &Option<String>| t.as_ref().is_some_and(|t| !t.is_empty());
        let newest = folder
            .meetings
            .iter()
            .zip(&folder.rows)
            .enumerate()
            .rev()
            .take(MOMENTS);
        let moments = newest.map(|(at, (m, r))| FolderMoment {
            meeting: folder.meeting(at),
            duration_ms: r.duration_ms,
            text: overview::gist(
                overview::read(m.summary.as_deref()).as_ref(),
                m.markdown.as_deref(),
            )
            .map(|t| overview::cut(&t, GIST)),
        });
        Ok(FolderOverview {
            standing: written
                .filter(|p| !p.is_empty())
                .zip(saved)
                .map(|(points, s)| FolderStanding {
                    points,
                    written_at: s.at,
                    is_old: folder.is_old(s),
                }),
            can_write: input.is_some(),
            is_writing: self.folders.writes(id),
            summarized: folder
                .meetings
                .iter()
                .filter(|m| filled(&m.summary) || filled(&m.markdown))
                .count() as u32,
            tasks: overview::group(&tasks, &folder.meetings, true)
                .into_iter()
                .map(|i| folder.item(i))
                .collect(),
            decisions,
            questions,
            curated: is_curated,
            moments: moments.collect(),
            people: folder.people(speakers),
            tags: tags
                .into_iter()
                .map(|(name, n)| FolderCount {
                    name,
                    meetings: n as u32,
                })
                .collect(),
        })
    }
}

impl Core {
    /// False: the folder has no such task.
    pub(crate) fn finish_task(
        &self,
        folder: &str,
        key: &String,
        done: bool,
    ) -> Result<bool, CoreError> {
        let folder = self.folder(folder)?;
        let tasks = overview::collect(&folder.meetings).1;
        let all = overview::group(&tasks, &folder.meetings, true);
        let Some(item) = all.iter().find(|i| i.keys.contains(key)) else {
            return Ok(false);
        };
        let marks = folder.marks_of(item, &tasks);
        let db = self.db();
        db.mark_done(&marks, done, now_ms()).map_err(database)?;
        Ok(true)
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// What the meetings of a folder say together. A big folder needs a moment.
    pub async fn folder_overview(&self, id: String) -> Result<FolderOverview, CoreError> {
        let core = self.0.clone();
        let work = RT.spawn_blocking(move || core.folder_overview(&id));
        work.await.unwrap_or(Err(CoreError::Cancelled))
    }

    /// The person marks a task as done, or as open again.
    pub fn finish_folder_task(
        &self,
        folder: String,
        key: String,
        done: bool,
    ) -> Result<(), CoreError> {
        match self.0.finish_task(&folder, &key, done)? {
            true => Ok(()),
            false => Err(invalid("This task is not there any more.")),
        }
    }

    /// The person takes a decision or a question away, or brings it back.
    pub fn hide_folder_item(
        &self,
        folder: String,
        kind: FolderItemKind,
        key: String,
        hidden: bool,
    ) -> Result<(), CoreError> {
        let (kind, folder) = (self::kind(kind), self.0.folder(&folder)?);
        let (decisions, _, questions) = overview::collect(&folder.meetings);
        let raw = if kind == Kind::Decision {
            decisions
        } else {
            questions
        };
        let all = overview::group(&raw, &folder.meetings, false);
        let fits = |i: &&Item| i.keys.contains(&key) || overview::curated_key(kind, &i.text) == key;
        let marks = match all.iter().find(fits) {
            Some(item) => folder.marks_of(item, &raw),
            None => {
                let saved = folder.standing.as_ref();
                let list = saved.and_then(|s| {
                    if kind == Kind::Decision {
                        s.decisions.as_ref()
                    } else {
                        s.questions.as_ref()
                    }
                });
                let list: Value = list
                    .and_then(|l| serde_json::from_str(l).ok())
                    .unwrap_or_default();
                let mut texts = list
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e["text"].as_str());
                let written = texts.any(|t| overview::curated_key(kind, js::trim(t)) == key);
                if !written
                    && !self
                        .0
                        .db()
                        .was_gone(&folder.id, kind.name(), &key)
                        .map_err(database)?
                {
                    return Err(invalid("This item is not there any more."));
                }
                vec![(folder.id.clone(), key)]
            }
        };
        self.0
            .db()
            .mark_gone(kind.name(), &marks, hidden, now_ms())
            .map_err(database)
    }
}
