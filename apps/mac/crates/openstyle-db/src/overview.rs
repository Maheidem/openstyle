//! The rows behind the overview of a folder (`folder-overview.ts`, `folder-standing.ts`).

use crate::{Db, Error, library::GONE};
use rusqlite::{OptionalExtension, Row, params};

/// A meeting of the folder, with its summary when it has one.
#[derive(Clone, Debug)]
pub struct InFolder {
    pub id: String,
    pub folder: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    pub duration_ms: Option<i64>,
    pub language: Option<String>,
    /// As JSON.
    pub guests: Option<String>,
    /// As JSON.
    pub summary: Option<String>,
    pub markdown: Option<String>,
    /// A summary is there, perhaps without its time.
    pub has_summary: bool,
    /// For the order: when it began, else when its row came. An old row can have neither.
    pub at: Option<i64>,
}

/// What the model wrote about a folder. All lists are JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub input_hash: String,
    pub points: String,
    pub decisions: Option<String>,
    pub questions: Option<String>,
    pub at: i64,
}

fn json(all: &[String]) -> String {
    serde_json::to_string(all).unwrap_or_default()
}

impl Db {
    /// Of these folders, the oldest first.
    pub fn meetings_of(&self, folders: &[String]) -> Result<Vec<InFolder>, Error> {
        let sql = "SELECT m.id, m.folder_id, m.title, m.started_at, m.duration_ms, m.language, m.calendar_attendees,
                s.summary_json, s.markdown, s.meeting_id IS NOT NULL, COALESCE(m.started_at, m.created_at)
            FROM meetings m LEFT JOIN meeting_summaries s ON s.meeting_id = m.id
            WHERE m.folder_id IN (SELECT value FROM json_each(?1))
            ORDER BY COALESCE(m.started_at, m.created_at), m.id";
        let row = |r: &Row| {
            Ok(InFolder {
                id: r.get(0)?,
                folder: r.get(1)?,
                title: r.get(2)?,
                started_at: r.get(3)?,
                duration_ms: r.get(4)?,
                language: r.get(5)?,
                guests: r.get(6)?,
                summary: r.get(7)?,
                markdown: r.get(8)?,
                has_summary: r.get(9)?,
                at: r.get(10)?,
            })
        };
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([json(folders)], row)?
            .collect::<Result<_, _>>()?)
    }

    /// The names of the speakers, each with its meeting.
    pub fn speakers_of(&self, folders: &[String]) -> Result<Vec<(String, String)>, Error> {
        let sql = "SELECT sp.meeting_id, sp.display_name FROM meeting_speakers sp JOIN meetings m ON m.id = sp.meeting_id
            WHERE m.folder_id IN (SELECT value FROM json_each(?1)) AND sp.merged_into IS NULL
              AND sp.display_name IS NOT NULL AND sp.display_name <> ''";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([json(folders)], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The tags, and how many meetings have each one. The most used first.
    pub fn tags_of(&self, folders: &[String]) -> Result<Vec<(String, i64)>, Error> {
        let sql = "SELECT t.name, COUNT(DISTINCT mt.meeting_id) AS n FROM meeting_tags mt
              JOIN tags t ON t.id = mt.tag_id JOIN meetings m ON m.id = mt.meeting_id
            WHERE m.folder_id IN (SELECT value FROM json_each(?1)) GROUP BY t.id ORDER BY n DESC, t.name";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([json(folders)], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The keys of the tasks that are done.
    pub fn done_items(&self, folders: &[String]) -> Result<Vec<String>, Error> {
        let sql = "SELECT item_key FROM folder_action_item_state
            WHERE folder_id IN (SELECT value FROM json_each(?1)) AND done = 1";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([json(folders)], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The keys of the items that the person took away. `kind`: `decision` or `question`.
    pub fn gone_items(&self, folders: &[String], kind: &str) -> Result<Vec<String>, Error> {
        let sql = "SELECT item_key FROM folder_item_dismissals
            WHERE folder_id IN (SELECT value FROM json_each(?1)) AND kind = ?2 AND dismissed = 1";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([json(folders), kind.into()], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Each key with the folder of its own meeting, so that the mark stays when the meeting moves with its folder.
    pub fn mark_done(&self, items: &[(String, String)], done: bool, now: i64) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        for (folder, key) in items {
            tx.execute(
                "INSERT INTO folder_action_item_state (folder_id, item_key, done, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(folder_id, item_key) DO UPDATE SET done = excluded.done, updated_at = excluded.updated_at",
                params![folder, key, done, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn mark_gone(
        &self,
        kind: &str,
        items: &[(String, String)],
        gone: bool,
        now: i64,
    ) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        for (folder, key) in items {
            tx.execute(
                "INSERT INTO folder_item_dismissals (folder_id, kind, item_key, dismissed, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(folder_id, kind, item_key)
                 DO UPDATE SET dismissed = excluded.dismissed, updated_at = excluded.updated_at",
                params![folder, kind, key, gone, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The person took this key away or brought it back before.
    pub fn was_gone(&self, folder: &str, kind: &str, key: &str) -> Result<bool, Error> {
        let sql = "SELECT 1 FROM folder_item_dismissals WHERE folder_id = ?1 AND kind = ?2 AND item_key = ?3";
        Ok(self.conn.prepare_cached(sql)?.exists([folder, kind, key])?)
    }

    pub fn standing(&self, folder: &str) -> Result<Option<Standing>, Error> {
        let sql = "SELECT input_hash, bullets_json, decisions_json, questions_json, generated_at
            FROM folder_standing WHERE folder_id = ?1";
        let row = |r: &Row| {
            Ok(Standing {
                input_hash: r.get(0)?,
                points: r.get(1)?,
                decisions: r.get(2)?,
                questions: r.get(3)?,
                at: r.get(4)?,
            })
        };
        Ok(self.conn.query_row(sql, [folder], row).optional()?)
    }

    /// An error when the folder went away in the meantime: then nothing is saved.
    pub fn save_standing(&self, folder: &str, s: &Standing) -> Result<(), Error> {
        let saved = self.conn.execute(
            "INSERT INTO folder_standing (folder_id, input_hash, bullets_json, decisions_json, questions_json, generated_at)
             SELECT id, ?2, ?3, ?4, ?5, ?6 FROM meeting_folders WHERE id = ?1
             ON CONFLICT(folder_id) DO UPDATE SET input_hash = excluded.input_hash, bullets_json = excluded.bullets_json,
               decisions_json = excluded.decisions_json, questions_json = excluded.questions_json,
               generated_at = excluded.generated_at",
            params![folder, s.input_hash, s.points, s.decisions, s.questions, s.at],
        )?;
        if saved == 0 { Err(GONE) } else { Ok(()) }
    }

    /// Only the newest runs about folders, or about persons, stay in the record.
    pub fn prune_runs(&self, scope: &str, kept: i64) -> Result<(), Error> {
        self.conn.execute(
            "DELETE FROM llm_runs WHERE scope = ?1 AND id NOT IN
               (SELECT id FROM llm_runs WHERE scope = ?1 ORDER BY started_at DESC LIMIT ?2)",
            params![scope, kept],
        )?;
        Ok(())
    }
}
