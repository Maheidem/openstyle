//! What Ask reads of the meetings (`chat/tools.ts`, `chat/items.ts`).

use crate::{Db, Error};
use rusqlite::{OptionalExtension, Row, params};

/// The facts of a meeting for a question.
#[derive(Clone, Debug)]
pub struct About {
    pub id: String,
    pub title: Option<String>,
    /// When it began, else when its row came.
    pub at: Option<i64>,
    pub duration_ms: Option<i64>,
    pub folder: Option<String>,
    /// As JSON.
    pub guests: Option<String>,
    /// As JSON.
    pub summary: Option<String>,
    pub markdown: Option<String>,
}

/// A text of a transcript, the corrected one when there is one.
#[derive(Clone, Debug)]
pub struct Said {
    pub is_mic: bool,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub label: Option<String>,
    pub text: String,
}

/// An open item that an agent or Ask wrote, with what the meetings say about it.
#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub kind: String,
    pub text: String,
    /// The oldest first.
    pub marks: Vec<Mark>,
}

#[derive(Clone, Debug)]
pub struct Mark {
    pub meeting: String,
    pub date: i64,
    pub status: String,
    pub owner: Option<String>,
    pub reason: Option<String>,
    pub blocked_by: Option<String>,
    pub quote_ok: bool,
}

fn json(all: &[String]) -> String {
    serde_json::to_string(all).unwrap_or_default()
}

fn said(r: &Row) -> rusqlite::Result<Said> {
    Ok(Said {
        is_mic: r.get::<_, String>(0)? == "mic",
        start_ms: r.get(1)?,
        end_ms: r.get(2)?,
        label: r.get(3)?,
        text: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
    })
}

const SAID: &str = "source, COALESCE(start_ms, 0), end_ms, speaker_label, COALESCE(NULLIF(enhanced_text, ''), text)";

impl Db {
    /// All meetings, or those of these folders, the oldest first.
    pub fn ask_meetings(&self, folders: Option<&[String]>) -> Result<Vec<String>, Error> {
        let sql = "SELECT id FROM meetings WHERE ?1 IS NULL OR folder_id IN (SELECT value FROM json_each(?1))
            ORDER BY COALESCE(started_at, created_at), id";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([folders.map(json)], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    pub fn ask_about(&self, meeting: &str) -> Result<Option<About>, Error> {
        let sql = "SELECT m.id, m.title, COALESCE(m.started_at, m.created_at), m.duration_ms, m.folder_id,
              m.calendar_attendees, s.summary_json, s.markdown
            FROM meetings m LEFT JOIN meeting_summaries s ON s.meeting_id = m.id WHERE m.id = ?1";
        let row = |r: &Row| {
            Ok(About {
                id: r.get(0)?,
                title: r.get(1)?,
                at: r.get(2)?,
                duration_ms: r.get(3)?,
                folder: r.get(4)?,
                guests: r.get(5)?,
                summary: r.get(6)?,
                markdown: r.get(7)?,
            })
        };
        Ok(self
            .conn
            .prepare_cached(sql)?
            .query_row([meeting], row)
            .optional()?)
    }

    /// Of these meetings, those of this time, the newest first.
    pub fn ask_between(
        &self,
        meetings: &[String],
        from: i64,
        to: i64,
    ) -> Result<Vec<String>, Error> {
        let sql = "SELECT id FROM meetings WHERE id IN (SELECT value FROM json_each(?1))
              AND COALESCE(started_at, created_at) >= ?2 AND COALESCE(started_at, created_at) < ?3
            ORDER BY COALESCE(started_at, created_at) DESC";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map(params![json(meetings), from, to], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// Of these meetings, those with a summary, the newest first.
    pub fn ask_summarized(&self, meetings: &[String]) -> Result<Vec<String>, Error> {
        let sql = "SELECT m.id FROM meetings m JOIN meeting_summaries s ON s.meeting_id = m.id
            WHERE m.id IN (SELECT value FROM json_each(?1)) ORDER BY COALESCE(m.started_at, m.created_at) DESC";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([json(meetings)], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// The numbers of the other voices, in the order in which they speak.
    pub fn ask_labels(&self, meeting: &str) -> Result<Vec<String>, Error> {
        let sql = "SELECT speaker_label FROM meeting_segments
            WHERE meeting_id = ?1 AND source = 'system' AND speaker_label IS NOT NULL
            GROUP BY speaker_label ORDER BY MIN(start_ms), speaker_label";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([meeting], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// The names that the meeting has.
    pub fn ask_names(&self, meeting: &str) -> Result<Vec<String>, Error> {
        let sql = "SELECT DISTINCT display_name FROM meeting_speakers WHERE meeting_id = ?1 AND merged_into IS NULL
              AND display_name IS NOT NULL AND TRIM(display_name) <> '' ORDER BY display_name";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([meeting], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// Each name with its meeting, as the table has them.
    pub fn ask_speakers(&self, folders: Option<&[String]>) -> Result<Vec<(String, String)>, Error> {
        let sql = "SELECT sp.meeting_id, sp.display_name FROM meeting_speakers sp JOIN meetings m ON m.id = sp.meeting_id
            WHERE (?1 IS NULL OR m.folder_id IN (SELECT value FROM json_each(?1))) AND sp.merged_into IS NULL
              AND sp.display_name IS NOT NULL AND TRIM(sp.display_name) <> ''";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([folders.map(json)], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The transcript, or what is said from `from` to before `to`.
    pub fn ask_said(&self, meeting: &str, time: Option<(i64, i64)>) -> Result<Vec<Said>, Error> {
        let sql = format!(
            "SELECT {SAID} FROM meeting_segments WHERE meeting_id = ?1 AND status = 'ok'
               AND (?2 IS NULL OR COALESCE(end_ms, start_ms) >= ?2) AND (?3 IS NULL OR start_ms < ?3)
             ORDER BY start_ms, idx, id"
        );
        let mut rows = self.conn.prepare_cached(&sql)?;
        let rows = rows.query_map(params![meeting, time.map(|t| t.0), time.map(|t| t.1)], said)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn ask_segment(&self, meeting: &str, id: &str) -> Result<Option<Said>, Error> {
        let sql = format!("SELECT {SAID} FROM meeting_segments WHERE id = ?1 AND meeting_id = ?2");
        Ok(self
            .conn
            .prepare_cached(&sql)?
            .query_row([id, meeting], said)
            .optional()?)
    }

    /// The end of the last text.
    pub fn ask_end(&self, meeting: &str) -> Result<i64, Error> {
        let sql = "SELECT MAX(COALESCE(end_ms, start_ms)) FROM meeting_segments WHERE meeting_id = ?1 AND status = 'ok'";
        Ok(self
            .conn
            .query_row(sql, [meeting], |r| r.get::<_, Option<i64>>(0))?
            .unwrap_or(0))
    }

    /// The tasks of this folder that are done.
    pub fn ask_done(&self, folder: Option<&str>) -> Result<Vec<String>, Error> {
        let sql =
            "SELECT item_key FROM folder_action_item_state WHERE done = 1 AND folder_id IS ?1";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([folder], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// Id, name, description and the count of meetings, by the name.
    #[allow(clippy::type_complexity)]
    pub fn ask_folders(&self) -> Result<Vec<(String, String, Option<String>, i64)>, Error> {
        let sql = "SELECT f.id, f.name, f.description, COUNT(m.id) FROM meeting_folders f LEFT JOIN meetings m ON m.folder_id = f.id
            GROUP BY f.id ORDER BY f.name";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Id, name and the folder around it, by the name.
    #[allow(clippy::type_complexity)]
    pub fn ask_targets(&self) -> Result<Vec<(String, String, Option<String>)>, Error> {
        let sql =
            "SELECT id, name, parent_id FROM meeting_folders ORDER BY name COLLATE NOCASE, id";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The longest text of a voice.
    pub fn ask_quote(&self, meeting: &str, label: &str) -> Result<Option<String>, Error> {
        let sql = "SELECT COALESCE(enhanced_text, text) FROM meeting_segments
            WHERE meeting_id = ?1 AND source = 'system' AND speaker_label = ?2
            ORDER BY LENGTH(COALESCE(enhanced_text, text)) DESC LIMIT 1";
        let mut row = self.conn.prepare_cached(sql)?;
        let text = row.query_row([meeting, label], |r| r.get(0)).optional()?;
        Ok(text.flatten())
    }

    /// Who speaks in this time, without the texts.
    pub fn ask_voices(&self, meeting: &str, from: i64, to: i64) -> Result<Vec<Said>, Error> {
        let sql = "SELECT DISTINCT speaker_label, source FROM meeting_segments
            WHERE meeting_id = ?1 AND status = 'ok' AND start_ms >= ?2 AND start_ms <= ?3";
        let row = |r: &Row| {
            Ok(Said {
                is_mic: r.get::<_, String>(1)? == "mic",
                start_ms: from,
                end_ms: None,
                label: r.get(0)?,
                text: String::new(),
            })
        };
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map(params![meeting, from, to], row)?
            .collect::<Result<_, _>>()?)
    }

    /// The open items of these meetings, and only what these meetings say about them. `None`: nobody wrote any for
    /// them, so the summaries count.
    pub fn ask_ledger(&self, meetings: &[String]) -> Result<Option<Vec<Entry>>, Error> {
        let meetings = json(meetings);
        let sql =
            "SELECT 1 FROM ledger_meetings WHERE meeting_id IN (SELECT value FROM json_each(?1))";
        if !self.conn.prepare_cached(sql)?.exists([&meetings])? {
            return Ok(None);
        }
        let sql = "SELECT i.id, i.kind, i.text, k.meeting_id, k.meeting_date, k.status, k.owner, k.reason, k.blocked_by, k.quote_ok
            FROM ledger_items i JOIN ledger_marks k ON k.item_id = i.id
            WHERE k.meeting_id IN (SELECT value FROM json_each(?1))
            ORDER BY i.created_at, i.id, k.meeting_date, k.written_at, k.id";
        let mut all: Vec<Entry> = vec![];
        let mut stmt = self.conn.prepare_cached(sql)?;
        let mut rows = stmt.query([&meetings])?;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            if all.last().is_none_or(|e| e.id != id) {
                all.push(Entry {
                    id,
                    kind: r.get(1)?,
                    text: r.get(2)?,
                    marks: vec![],
                });
            }
            let mark = Mark {
                meeting: r.get(3)?,
                date: r.get(4)?,
                status: r.get(5)?,
                owner: r.get(6)?,
                reason: r.get(7)?,
                blocked_by: r.get(8)?,
                quote_ok: r.get::<_, i64>(9)? == 1,
            };
            all.last_mut().expect("it is there").marks.push(mark);
        }
        Ok(Some(all))
    }
}
