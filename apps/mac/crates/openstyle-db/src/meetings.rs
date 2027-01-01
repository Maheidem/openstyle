//! The rows of `meetings` while a meeting is recorded or imported. The SQL is that of the routes of the
//! Electron app.

use crate::{Db, Error, Page, library::Within};
use rusqlite::{OptionalExtension, Row, params};

/// The text in `meetings.status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Recording,
    /// The app went away in the middle of the recording.
    Interrupted,
    Recorded,
    Transcribing,
    Transcribed,
    Summarized,
    Failed,
}

const STATES: [(State, &str); 7] = [
    (State::Recording, "recording"),
    (State::Interrupted, "interrupted"),
    (State::Recorded, "recorded"),
    (State::Transcribing, "transcribing"),
    (State::Transcribed, "transcribed"),
    (State::Summarized, "summarized"),
    (State::Failed, "failed"),
];

impl State {
    fn text(self) -> &'static str {
        let own = STATES.iter().find(|(state, _)| *state == self);
        own.expect("each state has a text").1
    }

    /// The table allows only these texts.
    fn of(text: &str) -> Self {
        let own = STATES.iter().find(|(_, own)| *own == text);
        own.map_or(Self::Failed, |(state, _)| *state)
    }
}

/// Who gave the title. A title of the AI comes only in the place of the first two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Default,
    File,
    Calendar,
    User,
}

/// The event of the calendar that belongs to a meeting. Times are milliseconds since 1970.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub url: Option<String>,
    /// JSON: a list of `{name, email, isOrganizer}`.
    pub attendees: String,
}

#[derive(Clone, Debug)]
pub struct NewMeeting {
    pub id: String,
    /// What the person typed.
    pub title: Option<String>,
    /// The name of an imported file, without its ending.
    pub file: Option<String>,
    pub event: Option<Event>,
    pub folder: Option<String>,
    pub audio_dir: String,
    pub started_at: i64,
    /// Of an import. `None`: the recording runs now.
    pub duration_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Meeting {
    pub id: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub duration_ms: Option<i64>,
    pub state: State,
    /// `None`: the sound is deleted.
    pub audio_dir: Option<String>,
    pub error: Option<String>,
    pub folder: Option<String>,
    pub event: Option<Event>,
    pub language: Option<String>,
    /// What the person wrote about it.
    pub context: Option<String>,
    /// It has corrected texts.
    pub enhanced: bool,
    /// A part of its summary is missing.
    pub partial: bool,
    /// By name.
    pub tags: Vec<String>,
}

const COLUMNS: &str = "id, title, started_at, ended_at, duration_ms, status, audio_dir, error, folder_id,
    calendar_event_id, calendar_title, calendar_start, calendar_end, calendar_url, calendar_attendees,
    language, context,
    EXISTS (SELECT 1 FROM meeting_segments s WHERE s.meeting_id = meetings.id AND s.enhanced_text <> ''),
    EXISTS (SELECT 1 FROM meeting_summaries s WHERE s.meeting_id = meetings.id AND s.partial = 1),
    (SELECT json_group_array(t.name ORDER BY t.name) FROM meeting_tags mt JOIN tags t ON t.id = mt.tag_id
       WHERE mt.meeting_id = meetings.id)";

fn meeting(r: &Row) -> rusqlite::Result<Meeting> {
    let event: Option<String> = r.get(9)?;
    let event = event.filter(|id| !id.is_empty()).map(|id| {
        Ok::<_, rusqlite::Error>(Event {
            id,
            title: r.get::<_, Option<_>>(10)?.unwrap_or_default(),
            start: r.get::<_, Option<_>>(11)?.unwrap_or_default(),
            end: r.get::<_, Option<_>>(12)?.unwrap_or_default(),
            url: r.get(13)?,
            attendees: r.get::<_, Option<_>>(14)?.unwrap_or("[]".into()),
        })
    });
    Ok(Meeting {
        id: r.get(0)?,
        title: r.get(1)?,
        started_at: r.get(2)?,
        ended_at: r.get(3)?,
        duration_ms: r.get(4)?,
        state: State::of(&r.get::<_, String>(5)?),
        audio_dir: r.get(6)?,
        error: r.get(7)?,
        folder: r.get(8)?,
        event: event.transpose()?,
        language: r.get(15)?,
        context: r.get(16)?,
        enhanced: r.get(17)?,
        partial: r.get(18)?,
        tags: serde_json::from_str(&r.get::<_, String>(19)?).unwrap_or_default(),
    })
}

impl NewMeeting {
    /// The title of the person, then that of the event, then the name of the file.
    fn title(&self) -> (Option<&str>, Source) {
        fn some(text: Option<&str>) -> Option<&str> {
            // As `trim` in JavaScript.
            let space = |c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}';
            text.map(|t| t.trim_matches(space))
                .filter(|t| !t.is_empty())
        }
        let event = self.event.as_ref().map(|e| &*e.title);
        let all = [
            (some(self.title.as_deref()), Source::User),
            (some(event), Source::Calendar),
            (self.file.as_deref().filter(|f| !f.is_empty()), Source::File),
        ];
        let first = all.into_iter().find(|(title, _)| title.is_some());
        first.unwrap_or((None, Source::Default))
    }
}

impl Db {
    /// An id for a new meeting: a random UUID, as the Electron app gives.
    pub fn new_meeting_id(&self) -> Result<String, Error> {
        let sql = "SELECT lower(hex(randomblob(16)))";
        let hex: String = self.conn.query_row(sql, [], |r| r.get(0))?;
        // Version 4, variant 1.
        let variant = ["8", "9", "a", "b"][hex.as_bytes()[16] as usize % 4];
        let (a, b, c, d, e) = (
            &hex[..8],
            &hex[8..12],
            &hex[13..16],
            &hex[17..20],
            &hex[20..],
        );
        Ok(format!("{a}-{b}-4{c}-{variant}{d}-{e}"))
    }

    pub fn add_meeting(&self, new: &NewMeeting) -> Result<(), Error> {
        let folder = "SELECT 1 FROM meeting_folders WHERE id = ?1";
        if let Some(id) = &new.folder
            && !self.conn.prepare_cached(folder)?.exists([id])?
        {
            return Err(Error::Invalid("This folder is not there any more."));
        }
        let known = "SELECT 1 FROM meetings WHERE id = ?1";
        if self.conn.prepare_cached(known)?.exists([&new.id])? {
            return Err(Error::Exists("A meeting with this id is there already."));
        }
        let (title, source) = new.title();
        let source = match source {
            Source::Default => "default",
            Source::File => "file",
            Source::Calendar => "calendar",
            Source::User => "user",
        };
        let state = match new.duration_ms {
            Some(_) => State::Recorded,
            None => State::Recording,
        };
        let event = new.event.as_ref();
        self.conn.execute(
            "INSERT INTO meetings (id, title, title_source, started_at, ended_at, duration_ms, status,
               audio_dir, created_at, calendar_event_id, calendar_title, calendar_start, calendar_end,
               calendar_url, calendar_attendees, folder_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CAST(unixepoch('subsec') * 1000 AS INTEGER),
               ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                new.id,
                title,
                source,
                new.started_at,
                new.duration_ms.map(|ms| new.started_at + ms),
                new.duration_ms,
                state.text(),
                new.audio_dir,
                event.map(|e| &e.id),
                event.map(|e| &e.title),
                event.map(|e| e.start),
                event.map(|e| e.end),
                event.and_then(|e| e.url.as_ref()),
                event.map(|e| &e.attendees),
                new.folder,
            ],
        )?;
        Ok(())
    }

    /// The microphone is open now. The row is older, so that a crash in between finds it.
    pub fn meeting_started(&self, id: &str, at: i64) -> Result<(), Error> {
        let sql = "UPDATE meetings SET started_at = ?2 WHERE id = ?1";
        self.conn.execute(sql, params![id, at])?;
        Ok(())
    }

    /// The recording of this row never started.
    pub fn forget_meeting(&self, id: &str) -> Result<(), Error> {
        let sql = "DELETE FROM meetings WHERE id = ?1 AND status = 'recording'";
        self.conn.execute(sql, [id])?;
        Ok(())
    }

    /// The recording has ended. `failed`: it could not go on, and `error` says why.
    pub fn end_meeting(
        &self,
        id: &str,
        ended_at: i64,
        duration_ms: i64,
        failed: bool,
        error: Option<&str>,
    ) -> Result<(), Error> {
        let state = if failed {
            State::Failed
        } else {
            State::Recorded
        };
        self.conn.execute(
            "UPDATE meetings SET ended_at = ?2, duration_ms = ?3, status = ?4, error = ?5 WHERE id = ?1",
            params![id, ended_at, duration_ms, state.text(), error],
        )?;
        Ok(())
    }

    /// At the start of the app nothing records and nothing works. A meeting that looks so was left by a
    /// crash. `repair` gets its id and folder, corrects its sound files and tells their length. It gives `None` for a meeting that
    /// another copy of the app still records.
    pub fn recover_meetings(
        &self,
        repair: impl Fn(&str, &str) -> Option<Option<i64>>,
    ) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE meetings SET status = 'failed', error = 'Interrupted — app quit during transcription'
             WHERE status = 'transcribing'",
            [],
        )?;
        let sql = "SELECT id, audio_dir FROM meetings WHERE status = 'recording'";
        let mut query = self.conn.prepare(sql)?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        for (id, folder) in rows.collect::<Result<Vec<(String, Option<String>)>, _>>()? {
            let ms = match folder.as_deref().map(|folder| repair(&id, folder)) {
                None => None,
                Some(None) => continue,
                Some(Some(ms)) => ms,
            };
            self.conn.execute(
                "UPDATE meetings SET status = 'interrupted', duration_ms = COALESCE(?2, duration_ms)
                 WHERE id = ?1 AND status = 'recording'",
                params![id, ms],
            )?;
        }
        Ok(())
    }

    /// The newest first, by the time when they came into the app.
    pub fn meetings(
        &self,
        within: Within,
        limit: u32,
        offset: u32,
    ) -> Result<Page<Meeting>, Error> {
        let (within, folder) = within.sql();
        let sql = format!(
            "SELECT {COLUMNS} FROM meetings WHERE {within} ORDER BY created_at DESC, id DESC LIMIT ?2 OFFSET ?3"
        );
        let mut query = self.conn.prepare_cached(&sql)?;
        let items = query
            .query_map(params![folder, limit, offset], meeting)?
            .collect::<Result<_, _>>()?;
        let sql = format!("SELECT count(*) FROM meetings WHERE {within}");
        let total = self.conn.query_row(&sql, [folder], |r| r.get(0))?;
        Ok(Page { items, total })
    }

    pub fn meeting(&self, id: &str) -> Result<Option<Meeting>, Error> {
        let sql = format!("SELECT {COLUMNS} FROM meetings WHERE id = ?1");
        let mut query = self.conn.prepare_cached(&sql)?;
        Ok(query.query_row([id], meeting).optional()?)
    }

    /// Deletes the sound of old meetings, and keeps their text. `delete` gets the id and the folder, and says
    /// whether the sound is gone.
    /// Setting `meeting_retention_days`: 30 without a good value, and "never" or "0" for no end.
    pub fn purge_meeting_audio(&self, delete: impl Fn(&str, &str) -> bool) -> Result<(), Error> {
        let setting = self.setting("meeting_retention_days")?;
        let setting = setting.as_deref().unwrap_or("").trim().to_lowercase();
        if setting == "never" || setting == "0" {
            return Ok(());
        }
        let days = number(&setting, 3650).unwrap_or(30);
        let mut query = self.conn.prepare(
            "SELECT id, audio_dir FROM meetings
             WHERE status != 'recording' AND retention_exempt = 0 AND audio_dir IS NOT NULL
               AND created_at < CAST(unixepoch('subsec') * 1000 AS INTEGER) - ?1 * 86400000",
        )?;
        let rows = query.query_map([days], |r| Ok((r.get(0)?, r.get(1)?)))?;
        for (id, folder) in rows.collect::<Result<Vec<(String, String)>, _>>()? {
            if delete(&id, &folder) {
                let sql = "UPDATE meetings SET audio_dir = NULL WHERE id = ?1";
                self.conn.execute(sql, [id])?;
            }
        }
        Ok(())
    }

    /// Setting `meeting_max_duration_hours`: 4 without a good value.
    pub fn longest_meeting_hours(&self) -> Result<u32, Error> {
        let setting = self
            .setting("meeting_max_duration_hours")?
            .unwrap_or_default();
        Ok(number(setting.trim(), 24).unwrap_or(4))
    }
}

/// Only digits, from 1 to `most`.
fn number(text: &str, most: u32) -> Option<u32> {
    let digits = text.bytes().all(|b| b.is_ascii_digit());
    let number: u32 = text.parse().ok().filter(|_| digits)?;
    (1..=most).contains(&number).then_some(number)
}
