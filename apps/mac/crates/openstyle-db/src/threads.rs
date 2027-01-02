//! The conversations of Ask (`chat/store.ts`). One belongs to a meeting, to a folder, or to all meetings. It goes
//! away with its meeting or its folder, and its messages go away with it.

use crate::{Db, Error};
use rusqlite::{OptionalExtension, Row, params};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    pub id: String,
    pub meeting: Option<String>,
    pub folder: Option<String>,
    /// The first question, or what the person wrote.
    pub title: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The lists are JSON.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    /// 0: not stored yet.
    pub id: i64,
    pub thread: String,
    pub is_user: bool,
    pub content: String,
    pub blocks: Option<String>,
    pub cites: Option<String>,
    pub trace: Option<String>,
    pub run: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub ms: Option<i64>,
    pub created_at: i64,
}

const GONE: Error = Error::Invalid("This conversation is not there any more.");
const THREAD: &str = "id, meeting_id, folder_id, title, created_at, updated_at";

fn thread(r: &Row) -> rusqlite::Result<Thread> {
    Ok(Thread {
        id: r.get(0)?,
        meeting: r.get(1)?,
        folder: r.get(2)?,
        title: r.get(3)?,
        created_at: r.get(4)?,
        updated_at: r.get(5)?,
    })
}

impl Db {
    /// `None` and `None`: about all meetings. Gives its id.
    pub fn add_thread(
        &self,
        meeting: Option<&str>,
        folder: Option<&str>,
        now: i64,
    ) -> Result<String, Error> {
        let id = self.new_meeting_id()?;
        let added = self.conn.execute(
            "INSERT INTO chat_threads (id, meeting_id, folder_id, title, created_at, updated_at)
             SELECT ?1, ?2, ?3, NULL, ?4, ?4
              WHERE (?2 IS NULL OR EXISTS (SELECT 1 FROM meetings WHERE id = ?2))
                AND (?3 IS NULL OR EXISTS (SELECT 1 FROM meeting_folders WHERE id = ?3))",
            params![id, meeting, folder, now],
        )?;
        match added {
            0 if meeting.is_some() => Err(Error::Invalid("This meeting is not there any more.")),
            0 => Err(Error::Invalid("This folder is not there any more.")),
            _ => Ok(id),
        }
    }

    /// The last used ones first.
    pub fn threads(
        &self,
        meeting: Option<&str>,
        folder: Option<&str>,
    ) -> Result<Vec<Thread>, Error> {
        let sql = format!(
            "SELECT {THREAD} FROM chat_threads WHERE meeting_id IS ?1 AND folder_id IS ?2
             ORDER BY updated_at DESC, created_at DESC, id DESC"
        );
        let mut rows = self.conn.prepare_cached(&sql)?;
        let rows = rows.query_map([meeting, folder], thread)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn thread(&self, id: &str) -> Result<Thread, Error> {
        let sql = format!("SELECT {THREAD} FROM chat_threads WHERE id = ?1");
        let row = self.conn.query_row(&sql, [id], thread).optional()?;
        row.ok_or(GONE)
    }

    pub fn rename_thread(&self, id: &str, title: &str) -> Result<(), Error> {
        let sql = "UPDATE chat_threads SET title = ?2 WHERE id = ?1";
        match self.conn.execute(sql, [id, title])? {
            0 => Err(GONE),
            _ => Ok(()),
        }
    }

    pub fn delete_thread(&self, id: &str) -> Result<(), Error> {
        let sql = "DELETE FROM chat_threads WHERE id = ?1";
        self.conn.execute(sql, [id])?;
        Ok(())
    }

    /// `title`: for a conversation that has none. Gives its id.
    pub fn add_message(&self, m: &Message, title: Option<&str>) -> Result<i64, Error> {
        let tx = self.conn.unchecked_transaction()?;
        let role = if m.is_user { "user" } else { "assistant" };
        let added = tx.execute(
            "INSERT INTO chat_messages (thread_id, role, content, blocks_json, cites_json, trace_json, run_id,
               model_id, provider, ms, created_at)
             SELECT id, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11 FROM chat_threads WHERE id = ?1",
            params![
                m.thread,
                role,
                m.content,
                m.blocks,
                m.cites,
                m.trace,
                m.run,
                m.model,
                m.provider,
                m.ms,
                m.created_at
            ],
        )?;
        if added == 0 {
            return Err(GONE);
        }
        let id = tx.last_insert_rowid();
        tx.execute(
            "UPDATE chat_threads SET updated_at = ?2, title = COALESCE(title, ?3) WHERE id = ?1",
            params![m.thread, m.created_at, title],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// The oldest first.
    pub fn messages(&self, thread: &str) -> Result<Vec<Message>, Error> {
        let sql = "SELECT id, thread_id, role, content, blocks_json, cites_json, trace_json, run_id, model_id, provider,
              ms, created_at FROM chat_messages WHERE thread_id = ?1 ORDER BY id";
        let row = |r: &Row| {
            Ok(Message {
                id: r.get(0)?,
                thread: r.get(1)?,
                is_user: r.get::<_, String>(2)? == "user",
                content: r.get(3)?,
                blocks: r.get(4)?,
                cites: r.get(5)?,
                trace: r.get(6)?,
                run: r.get(7)?,
                model: r.get(8)?,
                provider: r.get(9)?,
                ms: r.get(10)?,
                created_at: r.get(11)?,
            })
        };
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([thread], row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_blocks(&self, message: i64, blocks: &str) -> Result<(), Error> {
        let sql = "UPDATE chat_messages SET blocks_json = ?2 WHERE id = ?1";
        self.conn.execute(sql, params![message, blocks])?;
        Ok(())
    }
}
