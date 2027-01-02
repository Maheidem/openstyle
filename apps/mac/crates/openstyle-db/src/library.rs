//! The folders and the tags of the meetings, and what the person changes of one meeting. The rules are those of
//! the routes of the Electron app (`meeting-folders.ts`, `meeting-tags.ts`, `meetings.ts`).

use crate::{Db, Error, Event};
use rusqlite::{OptionalExtension, params};

/// The names of the colors in the database. The app shows fewer colors, so it must not write one back that
/// nobody chose.
pub const COLORS: [&str; 8] = [
    "red", "orange", "amber", "green", "teal", "blue", "violet", "pink",
];
/// In UTF-16 units, as JavaScript counts.
const LONGEST_FOLDER: usize = 60;
const LONGEST_TAG: usize = 40;
const LONGEST_TITLE: usize = 512;
const LONGEST_CONTEXT: usize = 2_000;
const MOST_TAGS: usize = 20;
const MOST_MOVED: usize = 200;

/// The numbers and times of a folder count the meetings of its own folders too.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// A name of `COLORS`.
    pub color: Option<String>,
    /// `None`: it is at the top. A folder in a folder has none of its own.
    pub parent: Option<String>,
    pub folders: i64,
    pub meetings: i64,
    pub first_at: Option<i64>,
    pub last_at: Option<i64>,
    pub duration_ms: i64,
}

/// What changes of a folder. `None` keeps what is there, and `Some(None)` takes it away.
#[derive(Clone, Copy, Debug, Default)]
pub struct FolderChange<'a> {
    pub name: Option<&'a str>,
    pub description: Option<Option<&'a str>>,
    pub color: Option<Option<&'a str>>,
    pub parent: Option<Option<&'a str>>,
}

/// Which meetings a list has.
#[derive(Clone, Copy, Debug)]
pub enum Within<'a> {
    All,
    NoFolder,
    /// Also those of its own folders.
    Folder(&'a str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub name: String,
    pub meetings: i64,
}

/// A summary that a newer one replaced.
#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub id: i64,
    pub markdown: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub created_at: Option<i64>,
    pub replaced_at: i64,
    /// A part of it was missing.
    pub partial: bool,
}

pub(crate) const GONE: Error = Error::Invalid("This folder is not there any more.");
const NO_MEETING: Error = Error::Invalid("This meeting is not there any more.");

fn space(c: char) -> bool {
    c == '\u{feff}' || c.is_whitespace() && c != '\u{85}'
}

/// As `trim` in JavaScript.
fn trim(text: &str) -> &str {
    text.trim_matches(space)
}

fn len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn now() -> &'static str {
    "CAST(unixepoch('subsec') * 1000 AS INTEGER)"
}

fn folder_name(name: &str) -> Result<&str, Error> {
    let name = trim(name);
    if name.is_empty() {
        return Err(Error::Invalid("A folder needs a name."));
    }
    if len(name) > LONGEST_FOLDER {
        return Err(Error::Invalid(
            "A folder name can have at most 60 characters.",
        ));
    }
    // A path joins the names with it.
    if name.contains('/') {
        return Err(Error::Invalid("A folder name cannot have \"/\"."));
    }
    Ok(name)
}

/// Small letters, and one space between the words.
fn tag_name(name: &str) -> Result<String, Error> {
    let small = trim(name).to_lowercase();
    let words = small.split(space).filter(|w| !w.is_empty());
    let name = words.collect::<Vec<_>>().join(" ");
    match len(&name) {
        0 => Err(Error::Invalid("A tag needs a name.")),
        1..=LONGEST_TAG => Ok(name),
        _ => Err(Error::Invalid("A tag can have at most 40 characters.")),
    }
}

/// What can run on many meetings (`stage-needs.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    Transcribe,
    Summarize,
    Enhance,
    Title,
}

const HAS_TEXT: &str = "EXISTS (SELECT 1 FROM meeting_segments ts
    WHERE ts.meeting_id = m.id AND ts.text IS NOT NULL AND ts.text <> '')";
const HAS_SUMMARY: &str = "EXISTS (SELECT 1 FROM meeting_summaries ms
    WHERE ms.meeting_id = m.id AND (COALESCE(ms.summary_json, '') <> '' OR COALESCE(ms.markdown, '') <> ''))";

impl Stage {
    pub const ALL: [Self; 4] = [
        Self::Transcribe,
        Self::Enhance,
        Self::Summarize,
        Self::Title,
    ];

    /// True for a meeting `m` that still needs it.
    fn needed(self) -> String {
        match self {
            // No transcript yet, a run that stopped, or pieces that failed.
            Self::Transcribe => "(m.status IN ('recorded', 'interrupted', 'failed')
                OR (m.status IN ('transcribed', 'summarized') AND EXISTS (SELECT 1 FROM meeting_segments fs
                  WHERE fs.meeting_id = m.id AND fs.status = 'failed')))"
                .into(),
            // No summary of this transcript, or one that is cut off.
            Self::Summarize => format!(
                "({HAS_TEXT} AND (m.status = 'transcribed' OR (m.status = 'summarized' AND COALESCE(
                   (SELECT partial FROM meeting_summaries ps WHERE ps.meeting_id = m.id), 0) = 1)))"
            ),
            // `enhanced_at` alone ends the need: a run can find nothing to correct.
            Self::Enhance => format!(
                "(m.status IN ('transcribed', 'summarized') AND {HAS_TEXT} AND m.enhanced_at IS NULL
                   AND NOT EXISTS (SELECT 1 FROM meeting_segments es WHERE es.meeting_id = m.id
                     AND es.enhanced_text IS NOT NULL AND es.enhanced_text <> ''))"
            ),
            // A title of the person, of the calendar or of a model stays.
            Self::Title => format!("(m.title_source IN ('default', 'file') AND {HAS_SUMMARY})"),
        }
    }
}

/// What a meeting has for a stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ready {
    pub state: crate::State,
    pub sound: bool,
    pub text: bool,
    pub summary: bool,
}

impl Within<'_> {
    /// The condition, with the id of the folder as `?1`.
    pub(crate) fn sql(self) -> (&'static str, Option<String>) {
        match self {
            Self::All => ("?1 IS NULL", None),
            Self::NoFolder => ("?1 IS NULL AND folder_id IS NULL", None),
            Self::Folder(id) => (
                "folder_id IN (SELECT ?1 UNION SELECT id FROM meeting_folders WHERE parent_id = ?1)",
                Some(id.into()),
            ),
        }
    }
}

impl Db {
    /// The meetings of a folder, and of the folders in it, that need this stage. The oldest first.
    pub fn needing(&self, folder: &str, stage: Stage) -> Result<Vec<String>, Error> {
        self.parent(folder)?.ok_or(GONE)?;
        let (within, id) = Within::Folder(folder).sql();
        let need = stage.needed();
        let sql = format!(
            "SELECT m.id FROM meetings m WHERE m.{within} AND {need} ORDER BY m.started_at, m.id"
        );
        let mut query = self.conn.prepare_cached(&sql)?;
        let rows = query.query_map([id], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// How many meetings of a folder need this stage, and how many of them have no sound any more.
    pub fn count_needing(&self, folder: &str, stage: Stage) -> Result<(i64, i64), Error> {
        let (within, id) = Within::Folder(folder).sql();
        let need = stage.needed();
        let sql = format!(
            "SELECT COUNT(*), COALESCE(SUM(m.audio_dir IS NULL), 0) FROM meetings m WHERE m.{within} AND {need}"
        );
        let mut query = self.conn.prepare_cached(&sql)?;
        Ok(query.query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }

    pub fn needs(&self, meeting: &str, stage: Stage) -> Result<bool, Error> {
        let need = stage.needed();
        let sql = format!("SELECT 1 FROM meetings m WHERE m.id = ?1 AND {need}");
        let mut query = self.conn.prepare_cached(&sql)?;
        let found: Option<i64> = query.query_row([meeting], |r| r.get(0)).optional()?;
        Ok(found.is_some())
    }

    /// `None`: no such meeting.
    pub fn ready(&self, meeting: &str) -> Result<Option<Ready>, Error> {
        let Some(row) = self.meeting(meeting)? else {
            return Ok(None);
        };
        let sql = format!("SELECT {HAS_TEXT}, {HAS_SUMMARY} FROM meetings m WHERE m.id = ?1");
        let mut query = self.conn.prepare_cached(&sql)?;
        let (text, summary) = query.query_row([meeting], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(Some(Ready {
            state: row.state,
            sound: row.audio_dir.is_some(),
            text,
            summary,
        }))
    }

    /// How this run ended: its state, and the kind of its first fault. `None`: no such run.
    pub fn run_end(&self, run: &str) -> Result<Option<(String, Option<String>)>, Error> {
        let sql = "SELECT r.status, COALESCE((SELECT s.error_kind FROM llm_run_steps s WHERE s.run_id = r.id
               AND s.status = 'failed' AND s.error_kind IS NOT NULL ORDER BY s.seq LIMIT 1), r.error_kind)
             FROM llm_runs r WHERE r.id = ?1";
        let mut query = self.conn.prepare_cached(sql)?;
        let row = query.query_row([run], |r| Ok((r.get(0)?, r.get(1)?)));
        Ok(row.optional()?)
    }

    /// By name.
    pub fn folders(&self) -> Result<Vec<Folder>, Error> {
        let mut query = self.conn.prepare_cached(
            "SELECT f.id, f.name, f.description, f.color, f.parent_id,
               (SELECT COUNT(*) FROM meeting_folders c WHERE c.parent_id = f.id),
               COUNT(m.id), MIN(m.started_at), MAX(m.started_at), COALESCE(SUM(m.duration_ms), 0)
             FROM meeting_folders f LEFT JOIN meetings m
               ON m.folder_id IN (SELECT s.id FROM meeting_folders s WHERE s.id = f.id OR s.parent_id = f.id)
             GROUP BY f.id ORDER BY f.name COLLATE NOCASE, f.id",
        )?;
        let rows = query.query_map([], |r| {
            let color: Option<String> = r.get(3)?;
            Ok(Folder {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                color: color.filter(|c| COLORS.contains(&&**c)),
                parent: r.get(4)?,
                folders: r.get(5)?,
                meetings: r.get(6)?,
                first_at: r.get(7)?,
                last_at: r.get(8)?,
                duration_ms: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// `None`: no such folder.
    fn parent(&self, id: &str) -> Result<Option<Option<String>>, Error> {
        let sql = "SELECT parent_id FROM meeting_folders WHERE id = ?1";
        let mut query = self.conn.prepare_cached(sql)?;
        Ok(query.query_row([id], |r| r.get(0)).optional()?)
    }

    fn has_folders(&self, id: &str) -> Result<bool, Error> {
        let sql = "SELECT 1 FROM meeting_folders WHERE parent_id = ?1";
        Ok(self.conn.prepare_cached(sql)?.exists([id])?)
    }

    /// There are only two levels. `moved`: the folder that goes there.
    fn check_parent(&self, parent: Option<&str>, moved: Option<&str>) -> Result<(), Error> {
        const DEEP: Error = Error::Invalid("Folders can have only 2 levels.");
        let Some(parent) = parent else { return Ok(()) };
        if moved == Some(parent) {
            return Err(DEEP);
        }
        match self.parent(parent)? {
            None => Err(GONE),
            Some(Some(_)) => Err(DEEP),
            Some(None) if moved.map_or(Ok(false), |m| self.has_folders(m))? => Err(DEEP),
            Some(None) => Ok(()),
        }
    }

    /// Small and large letters are the same, also those that SQLite does not know.
    fn check_name(&self, name: &str, parent: Option<&str>, own: Option<&str>) -> Result<(), Error> {
        let sql = "SELECT id, name FROM meeting_folders WHERE COALESCE(parent_id, '') = ?1";
        let mut query = self.conn.prepare_cached(sql)?;
        let rows = query.query_map([parent.unwrap_or("")], |r| Ok((r.get(0)?, r.get(1)?)))?;
        for row in rows {
            let (id, other): (String, String) = row?;
            if own != Some(&*id) && other.to_lowercase() == name.to_lowercase() {
                return Err(Error::Exists("A folder with this name is there already."));
            }
        }
        Ok(())
    }

    /// Gives its id.
    pub fn add_folder(
        &self,
        name: &str,
        description: Option<&str>,
        color: Option<&str>,
        parent: Option<&str>,
    ) -> Result<String, Error> {
        let name = folder_name(name)?;
        check_color(color)?;
        let tx = self.conn.unchecked_transaction()?;
        self.check_parent(parent, None)?;
        self.check_name(name, parent, None)?;
        let id = self.new_meeting_id()?;
        let now = now();
        tx.execute(
            &format!(
                "INSERT INTO meeting_folders (id, name, description, color, parent_id, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, {now}, {now})"
            ),
            params![id, name, description, color, parent],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Its color and all else stay as they are.
    pub fn rename_folder(&self, id: &str, name: &str) -> Result<(), Error> {
        let name = Some(name);
        self.change_folder(
            id,
            FolderChange {
                name,
                ..FolderChange::default()
            },
        )
    }

    pub fn describe_folder(&self, id: &str, text: Option<&str>) -> Result<(), Error> {
        let description = Some(text);
        self.change_folder(
            id,
            FolderChange {
                description,
                ..FolderChange::default()
            },
        )
    }

    /// Only after the person chose it.
    pub fn color_folder(&self, id: &str, color: Option<&str>) -> Result<(), Error> {
        let color = Some(color);
        self.change_folder(
            id,
            FolderChange {
                color,
                ..FolderChange::default()
            },
        )
    }

    /// `None`: to the top.
    pub fn move_folder(&self, id: &str, parent: Option<&str>) -> Result<(), Error> {
        let parent = Some(parent);
        self.change_folder(
            id,
            FolderChange {
                parent,
                ..FolderChange::default()
            },
        )
    }

    /// All of it or nothing.
    pub fn change_folder(&self, id: &str, new: FolderChange) -> Result<(), Error> {
        let name = new.name.map(folder_name).transpose()?;
        check_color(new.color.flatten())?;
        self.together(|db| {
            let old = db.parent(id)?.ok_or(GONE)?;
            let parent = new.parent.unwrap_or(old.as_deref());
            let moves = parent != old.as_deref();
            if moves {
                db.check_parent(parent, Some(id))?;
            }
            if name.is_some() || moves {
                let sql = "SELECT name FROM meeting_folders WHERE id = ?1";
                let own: String = db.conn.query_row(sql, [id], |r| r.get(0))?;
                db.check_name(name.unwrap_or(&own), parent, Some(id))?;
            }
            db.conn.execute(
                &format!(
                    "UPDATE meeting_folders SET name = COALESCE(?2, name),
                       description = CASE WHEN ?3 THEN ?4 ELSE description END,
                       color = CASE WHEN ?5 THEN ?6 ELSE color END,
                       parent_id = ?7, updated_at = {} WHERE id = ?1",
                    now()
                ),
                params![
                    id,
                    name,
                    new.description.is_some(),
                    new.description.flatten(),
                    new.color.is_some(),
                    new.color.flatten(),
                    parent
                ],
            )?;
            Ok(())
        })
    }

    /// Only an empty folder goes away, so no meeting loses its place without a word.
    pub fn delete_folder(&self, id: &str) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        self.parent(id)?.ok_or(GONE)?;
        if self.has_folders(id)? {
            let text = "Move or delete the folders in this folder first.";
            return Err(Error::Invalid(text));
        }
        let sql = "SELECT 1 FROM meetings WHERE folder_id = ?1";
        if tx.prepare(sql)?.exists([id])? {
            let text = "Move the meetings before you delete this folder.";
            return Err(Error::Invalid(text));
        }
        tx.execute("DELETE FROM meeting_folders WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// All of them or none. `None`: out of their folders.
    pub fn move_meetings(&self, ids: &[String], folder: Option<&str>) -> Result<(), Error> {
        if ids.is_empty() || ids.len() > MOST_MOVED {
            return Err(Error::Invalid("Move between 1 and 200 meetings at once."));
        }
        let tx = self.conn.unchecked_transaction()?;
        if let Some(folder) = folder {
            self.parent(folder)?.ok_or(GONE)?;
        }
        for id in ids {
            let sql = "UPDATE meetings SET folder_id = ?2 WHERE id = ?1";
            if tx.execute(sql, params![id, folder])? == 0 {
                return Err(NO_MEETING);
            }
            self.move_index(id, folder.unwrap_or_default())?;
        }
        tx.commit()?;
        Ok(())
    }

    /// By name, also those that no meeting has any more.
    pub fn tags(&self) -> Result<Vec<Tag>, Error> {
        let mut query = self.conn.prepare_cached(
            "SELECT t.name, COUNT(mt.meeting_id) FROM tags t LEFT JOIN meeting_tags mt ON mt.tag_id = t.id
             GROUP BY t.id ORDER BY t.name",
        )?;
        let rows = query.query_map([], |r| {
            Ok(Tag {
                name: r.get(0)?,
                meetings: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The whole list of a meeting. A tag that stays keeps who gave it. Gives the list as it is stored.
    pub fn set_tags(&self, meeting: &str, names: &[String]) -> Result<Vec<String>, Error> {
        let mut all: Vec<String> = vec![];
        for name in names {
            let name = tag_name(name)?;
            if !all.contains(&name) {
                all.push(name);
            }
        }
        if all.len() > MOST_TAGS {
            return Err(Error::Invalid("A meeting can have at most 20 tags."));
        }
        let tx = self.conn.unchecked_transaction()?;
        if !self.has_meeting(meeting)? {
            return Err(NO_MEETING);
        }
        let now = now();
        for name in &all {
            let sql = format!(
                "INSERT INTO tags (id, name, created_at) VALUES (?1, ?2, {now}) ON CONFLICT(name) DO NOTHING"
            );
            tx.execute(&sql, [&self.new_meeting_id()?, name])?;
            let sql = format!(
                "INSERT OR IGNORE INTO meeting_tags (meeting_id, tag_id, source, created_at)
                 SELECT ?1, id, 'user', {now} FROM tags WHERE name = ?2"
            );
            tx.execute(&sql, [meeting, name])?;
        }
        for old in self.meeting_tags(meeting)? {
            if !all.contains(&old) {
                let sql = "DELETE FROM meeting_tags WHERE meeting_id = ?1
                     AND tag_id = (SELECT id FROM tags WHERE name = ?2)";
                tx.execute(sql, [meeting, &old])?;
            }
        }
        tx.commit()?;
        self.meeting_tags(meeting)
    }

    /// The title is of the person from now on: no model writes over it.
    pub fn rename_meeting(&self, id: &str, title: &str) -> Result<(), Error> {
        let title = trim(title);
        if title.is_empty() || len(title) > LONGEST_TITLE {
            let text = "A title needs between 1 and 512 characters.";
            return Err(Error::Invalid(text));
        }
        let sql = "UPDATE meetings SET title = ?2, title_source = 'user' WHERE id = ?1";
        self.change_meeting(sql, id, Some(title))
    }

    /// A title of the language model that the person asked for. It goes over each other one.
    pub fn set_ai_title(&self, id: &str, title: &str) -> Result<(), Error> {
        let sql = "UPDATE meetings SET title = ?2, title_source = 'ai' WHERE id = ?1";
        self.change_meeting(sql, id, Some(title))
    }

    /// What the models should know about the meeting.
    pub fn set_context(&self, id: &str, text: &str) -> Result<(), Error> {
        let text = trim(text);
        if len(text) > LONGEST_CONTEXT {
            return Err(Error::Invalid(
                "The context can have at most 2000 characters.",
            ));
        }
        self.change_meeting(
            "UPDATE meetings SET context = ?2 WHERE id = ?1",
            id,
            Some(text),
        )
    }

    fn change_meeting(&self, sql: &str, id: &str, value: Option<&str>) -> Result<(), Error> {
        match self.conn.execute(sql, params![id, value])? {
            0 => Err(NO_MEETING),
            _ => Ok(()),
        }
    }

    /// The event of a meeting, or none any more. Its title comes and goes with it, but a title of the person
    /// stays.
    pub fn set_event(&self, id: &str, event: Option<&Event>) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        let sql = "SELECT title, title_source, calendar_title FROM meetings WHERE id = ?1";
        type Old = (Option<String>, Option<String>, Option<String>);
        let old: Option<Old> = tx
            .query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        let (title, source, of_event) = old.ok_or(NO_MEETING)?;
        let (title, source) = match event {
            Some(event) => {
                let new = trim(&event.title);
                let empty = title.as_deref().is_none_or(|t| trim(t).is_empty());
                let inherited = empty || title == of_event;
                match inherited || source.as_deref() != Some("user") && !new.is_empty() {
                    true if new.is_empty() => (None, Some("default".into())),
                    true => (Some(new.to_owned()), Some("calendar".into())),
                    false => (title, source),
                }
            }
            None => {
                let same = of_event.is_some() && title == of_event;
                match same || source.as_deref() == Some("calendar") {
                    true => (None, Some("default".into())),
                    false => (title, source),
                }
            }
        };
        tx.execute(
            "UPDATE meetings SET title = ?2, title_source = ?3, calendar_event_id = ?4, calendar_title = ?5,
               calendar_start = ?6, calendar_end = ?7, calendar_url = ?8, calendar_attendees = ?9 WHERE id = ?1",
            params![
                id,
                title,
                source,
                event.map(|e| &e.id),
                event.map(|e| &e.title),
                event.map(|e| e.start),
                event.map(|e| e.end),
                event.and_then(|e| e.url.as_ref()),
                event.map(|e| &e.attendees),
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// With all that belongs to it. False: it was gone already.
    pub fn delete_meeting(&self, id: &str) -> Result<bool, Error> {
        let sql = "DELETE FROM meetings WHERE id = ?1";
        Ok(self.conn.execute(sql, [id])? > 0)
    }

    /// The newest first.
    pub fn summary_versions(&self, meeting: &str) -> Result<Vec<Version>, Error> {
        let mut query = self.conn.prepare_cached(
            "SELECT id, markdown, llm_provider, llm_model, created_at, replaced_at, partial
             FROM meeting_summary_versions WHERE meeting_id = ?1 ORDER BY id DESC",
        )?;
        let rows = query.query_map([meeting], |r| {
            Ok(Version {
                id: r.get(0)?,
                markdown: r.get(1)?,
                provider: r.get(2)?,
                model: r.get(3)?,
                created_at: r.get(4)?,
                replaced_at: r.get(5)?,
                partial: r.get::<_, Option<i64>>(6)? == Some(1),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn check_color(color: Option<&str>) -> Result<(), Error> {
    match color.is_none_or(|c| COLORS.contains(&c)) {
        true => Ok(()),
        false => Err(Error::Invalid("Openstyle does not have this color.")),
    }
}
