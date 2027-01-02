//! The rows as the tools of the agents give them: each column with its name, as the routes of the Electron app.
use crate::{Db, Error, library::Within};
use rusqlite::{OptionalExtension, Params, Row, params, params_from_iter, types::ValueRef};
use serde_json::{Map, Value};

fn json(row: &Row) -> rusqlite::Result<Value> {
    let all = row.as_ref();
    let mut out = Map::new();
    for i in 0..all.column_count() {
        let value = match row.get_ref(i)? {
            ValueRef::Integer(n) => n.into(),
            // JavaScript writes 2.0 as 2.
            ValueRef::Real(n) if n.fract() == 0.0 && n.abs() < 1e15 => (n as i64).into(),
            ValueRef::Real(n) => n.into(),
            ValueRef::Text(text) => String::from_utf8_lossy(text).into(),
            ValueRef::Null | ValueRef::Blob(_) => Value::Null,
        };
        out.insert(all.column_name(i)?.into(), value);
    }
    Ok(out.into())
}

/// A mark that an agent writes on an open item.
#[derive(Debug, Clone)]
pub struct NewMark<'a> {
    pub meeting: &'a str,
    pub status: &'a str,
    pub quote: &'a str,
    /// Where the meeting says it. Only when one segment has all of it.
    pub quote_at: Option<i64>,
    /// The meeting says it.
    pub quote_ok: bool,
    pub owner: Option<&'a str>,
    pub reason: Option<&'a str>,
    pub writer: &'a str,
}

/// The start of a segment, its raw text, and the corrected one.
pub type Twice = (i64, Option<String>, Option<String>);

/// One page of a list of the agents.
#[derive(Debug, Clone, Copy)]
pub struct Cut {
    pub limit: i64,
    pub offset: i64,
}

impl Db {
    fn rows(&self, sql: &str, values: impl Params) -> Result<Vec<Value>, Error> {
        let mut query = self.conn.prepare_cached(sql)?;
        let rows = query.query_map(values, json)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The page, and the number of all rows that fit. The newest row is the first.
    fn cut(
        &self,
        table: &str,
        filter: &[&str],
        values: &[String],
        cut: Cut,
    ) -> Result<(Vec<Value>, i64), Error> {
        let filter = match filter {
            [] => String::new(),
            all => format!("WHERE {}", all.join(" AND ")),
        };
        let sql = format!("SELECT count(*) FROM {table} {filter}");
        let count = params_from_iter(values);
        let total = self.conn.query_row(&sql, count, |r| r.get(0))?;
        let Cut { limit, offset } = cut;
        let sql = format!(
            "SELECT * FROM {table} {filter} ORDER BY created_at DESC, id DESC LIMIT {limit} OFFSET {offset}"
        );
        Ok((self.rows(&sql, params_from_iter(values))?, total))
    }

    pub fn agent_vocabulary(&self, search: &str, cut: Cut) -> Result<(Vec<Value>, i64), Error> {
        match search.trim() {
            "" => self.cut("vocabulary", &[], &[], cut),
            text => {
                let filter = ["(term LIKE ?1 OR notes LIKE ?1)"];
                self.cut("vocabulary", &filter, &[format!("%{text}%")], cut)
            }
        }
    }

    pub fn agent_term(&self, id: i64) -> Result<Option<Value>, Error> {
        let sql = "SELECT id, term, notes FROM vocabulary WHERE id = ?1";
        Ok(self.rows(sql, [id])?.pop())
    }

    /// Adds the entries that are new. How many it added.
    pub fn agent_add_terms(&self, all: &[(String, Option<String>)]) -> Result<usize, Error> {
        self.together(|db| {
            let sql = "INSERT OR IGNORE INTO vocabulary (term, notes) VALUES (?1, ?2)";
            let mut query = db.conn.prepare_cached(sql)?;
            let mut added = 0;
            for entry in all {
                added += query.execute((&entry.0, &entry.1))?;
            }
            Ok(added)
        })
    }

    /// `from` and `to`: days of this Mac, `YYYY-MM-DD`, both included.
    pub fn agent_dictations(
        &self,
        search: &str,
        from: Option<&str>,
        to: Option<&str>,
        cut: Cut,
    ) -> Result<(Vec<Value>, i64), Error> {
        let (mut filter, mut values) = (vec![], vec![]);
        let search = search.trim();
        match search.chars().count() {
            0 => {}
            // The trigram index needs three characters.
            1..3 => {
                filter.push("(raw_text LIKE ?1 OR cleaned_text LIKE ?1 OR voice_model LIKE ?1)");
                values.push(format!("%{search}%"));
            }
            _ => {
                filter.push("id IN (SELECT rowid FROM transcription_history_fts WHERE transcription_history_fts MATCH ?1)");
                values.push(format!("\"{}\"", search.replace('"', "\"\"")));
            }
        }
        // `?` takes the next value: each part has one.
        if let Some(day) = from {
            filter.push("created_at >= datetime(?, 'utc')");
            values.push(day.into());
        }
        if let Some(day) = to {
            filter.push("created_at < datetime(?, '+1 day', 'utc')");
            values.push(day.into());
        }
        self.cut("transcription_history", &filter, &values, cut)
    }

    pub fn agent_dictation(&self, id: i64) -> Result<Option<Value>, Error> {
        let sql = "SELECT * FROM transcription_history WHERE id = ?1";
        Ok(self.rows(sql, [id])?.pop())
    }

    /// When the folder came, and its last change.
    pub fn folder_times(&self, id: &str) -> Result<(i64, i64), Error> {
        let sql = "SELECT created_at, updated_at FROM meeting_folders WHERE id = ?1";
        let mut query = self.conn.prepare_cached(sql)?;
        Ok(query.query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }

    /// When a meeting of these folders began, or when somebody wrote its summary: the last of all.
    pub fn last_activity(&self, folder: &str) -> Result<Option<i64>, Error> {
        let (within, id) = Within::Folder(folder).sql();
        let sql = format!(
            "SELECT NULLIF(MAX(MAX(COALESCE(m.started_at, 0), COALESCE(s.created_at, 0))), 0)
             FROM meetings m LEFT JOIN meeting_summaries s ON s.meeting_id = m.id WHERE m.{within}"
        );
        Ok(self.conn.query_row(&sql, [id], |r| r.get(0))?)
    }

    /// The marks that the meetings of this list made on the open items, with the item. The items and the marks of each
    /// one are in the order of time.
    pub fn agent_marks(&self, within: Within, kind: Option<&str>) -> Result<Vec<Value>, Error> {
        let (within, id) = within.sql();
        let sql = format!(
            "SELECT i.id, i.kind, i.text, k.meeting_id AS meetingId, k.meeting_date AS date, k.status, k.owner, k.reason,
               k.blocked_by AS blockedBy, k.quote, k.quote_ok AS quoteOk
             FROM ledger_items i JOIN ledger_marks k ON k.item_id = i.id
             WHERE k.meeting_id IN (SELECT id FROM meetings WHERE {within}) AND (?2 IS NULL OR i.kind = ?2)
             ORDER BY i.created_at, i.id, k.meeting_date, k.written_at, k.id"
        );
        self.rows(&sql, params![id, kind])
    }

    /// The folder of a meeting. `None`: no such meeting.
    pub fn folder_of_meeting(&self, id: &str) -> Result<Option<Option<String>>, Error> {
        let sql = "SELECT folder_id FROM meetings WHERE id = ?1";
        let mut query = self.conn.prepare_cached(sql)?;
        Ok(query.query_row([id], |r| r.get(0)).optional()?)
    }

    /// The folder of an open item. `None`: no such item.
    pub fn folder_of_item(&self, id: &str) -> Result<Option<Option<String>>, Error> {
        let sql = "SELECT folder_id FROM ledger_items WHERE id = ?1";
        let mut query = self.conn.prepare_cached(sql)?;
        Ok(query.query_row([id], |r| r.get(0)).optional()?)
    }

    /// A new open item in the folder of its meeting, with its first mark. Gives both ids.
    pub fn add_item(
        &self,
        kind: &str,
        text: &str,
        mark: &NewMark,
    ) -> Result<(String, String), Error> {
        self.together(|db| {
            let id = db.new_meeting_id()?;
            db.conn.execute(
                "INSERT INTO ledger_items (id, folder_id, kind, text, first_meeting_id, created_at)
                 SELECT ?1, folder_id, ?2, ?3, id, COALESCE(started_at, created_at) FROM meetings WHERE id = ?4",
                params![id, kind, text, mark.meeting],
            )?;
            let mark = db.add_mark(&id, mark)?;
            Ok((id, mark))
        })
    }

    /// Gives its id. The marks before it stay.
    pub fn add_mark(&self, item: &str, mark: &NewMark) -> Result<String, Error> {
        let id = self.new_meeting_id()?;
        self.conn.execute(
            "INSERT INTO ledger_marks (id, item_id, meeting_id, meeting_date, status, owner, reason, blocked_by,
               quote, quote_start_ms, quote_ok, writer_model, written_at)
             SELECT ?1, ?2, id, COALESCE(started_at, created_at), ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10,
               CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM meetings WHERE id = ?3",
            params![
                id,
                item,
                mark.meeting,
                mark.status,
                mark.owner,
                mark.reason,
                mark.quote,
                mark.quote_at,
                mark.quote_ok,
                mark.writer
            ],
        )?;
        Ok(id)
    }

    /// `None` keeps what is there. False: no such item.
    pub fn change_item(
        &self,
        id: &str,
        text: Option<&str>,
        kind: Option<&str>,
    ) -> Result<bool, Error> {
        let sql = "UPDATE ledger_items SET text = COALESCE(?2, text), kind = COALESCE(?3, kind) WHERE id = ?1";
        Ok(self.conn.execute(sql, params![id, text, kind])? > 0)
    }

    /// Its marks go too. False: no such item.
    pub fn delete_item(&self, id: &str) -> Result<bool, Error> {
        let sql = "DELETE FROM ledger_items WHERE id = ?1";
        Ok(self.conn.execute(sql, [id])? > 0)
    }

    /// What a meeting says.
    pub fn said_twice(&self, meeting: &str) -> Result<Vec<Twice>, Error> {
        let sql = "SELECT start_ms, text, enhanced_text FROM meeting_segments
            WHERE meeting_id = ?1 AND status = 'ok' ORDER BY start_ms, idx, id";
        let mut query = self.conn.prepare_cached(sql)?;
        let rows = query.query_map([meeting], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The short form for a list. The newest row is the first.
    pub fn agent_meetings(&self, within: Within, cut: Cut) -> Result<(Vec<Value>, i64), Error> {
        let (within, id) = within.sql();
        let sql = format!("SELECT count(*) FROM meetings WHERE {within}");
        let total = self.conn.query_row(&sql, [&id], |r| r.get(0))?;
        let Cut { limit, offset } = cut;
        let sql = format!(
            "SELECT id, title, started_at, duration_ms, status, folder_id FROM meetings WHERE {within}
             ORDER BY created_at DESC, id DESC LIMIT {limit} OFFSET {offset}"
        );
        Ok((self.rows(&sql, [id])?, total))
    }

    pub fn agent_meeting(&self, id: &str) -> Result<Option<Value>, Error> {
        Ok(self
            .rows("SELECT * FROM meetings WHERE id = ?1", [id])?
            .pop())
    }

    /// The summary that counts now.
    pub fn agent_summary(&self, meeting: &str) -> Result<Option<Value>, Error> {
        let sql = "SELECT markdown, llm_provider, llm_model, cost_usd, created_at, meeting_id, input_tokens, output_tokens,
              summary_json, partial FROM meeting_summaries WHERE meeting_id = ?1";
        let mut row = self.rows(sql, [meeting])?.pop();
        if let Some(row) = &mut row {
            row["partial"] = (row["partial"] == 1).into();
        }
        Ok(row)
    }

    /// The summaries that a newer one replaced, the newest first.
    pub fn agent_versions(&self, meeting: &str) -> Result<Vec<Value>, Error> {
        let sql = "SELECT id, markdown, llm_provider, llm_model, created_at, replaced_at, partial
            FROM meeting_summary_versions WHERE meeting_id = ?1 ORDER BY id DESC";
        let mut rows = self.rows(sql, [meeting])?;
        for row in &mut rows {
            row["partial"] = (row["partial"] == 1).into();
        }
        Ok(rows)
    }

    /// All pieces of the sound, and those that failed.
    pub fn agent_segments(&self, meeting: &str) -> Result<(i64, i64), Error> {
        let sql = "SELECT count(*), COALESCE(SUM(status = 'failed'), 0) FROM meeting_segments WHERE meeting_id = ?1";
        let counts = self
            .conn
            .query_row(sql, [meeting], |r| Ok((r.get(0)?, r.get(1)?)));
        Ok(counts?)
    }

    /// The voices of a meeting, the texts without a voice, and when the person changed a voice last.
    pub fn agent_speakers(&self, meeting: &str) -> Result<(Vec<Value>, i64, Option<i64>), Error> {
        let sql = "SELECT s.speaker_label AS label, COUNT(*) AS segmentCount,
              (SELECT COALESCE(q.enhanced_text, q.text) FROM meeting_segments q WHERE q.meeting_id = ?1 AND q.source = 'system'
                 AND q.speaker_label = s.speaker_label ORDER BY LENGTH(COALESCE(q.enhanced_text, q.text)) DESC LIMIT 1) AS quote,
              p.display_name AS displayName, p.suggested_name AS suggestedName, p.suggested_evidence AS suggestedEvidence,
              CASE p.suggested_kind WHEN 'role' THEN 'role' ELSE 'name' END AS suggestedKind, p.merged_into AS mergedInto,
              COALESCE(p.auto_assigned, 0) AS autoAssigned,
              CASE WHEN p.auto_source IN ('voiceprint', 'calendar_1on1') THEN p.auto_source END AS autoSource,
              p.auto_confidence AS autoConfidence
            FROM meeting_segments s LEFT JOIN meeting_speakers p ON p.meeting_id = ?1 AND p.speaker_label = s.speaker_label
            WHERE s.meeting_id = ?1 AND s.source = 'system' AND s.speaker_label IS NOT NULL GROUP BY s.speaker_label";
        let mut all = self.rows(sql, [meeting])?;
        for row in &mut all {
            row["autoAssigned"] = (row["autoAssigned"] == 1).into();
            if let Some(quote) = row["quote"].as_str() {
                // In UTF-16 units, as JavaScript cuts.
                let units: Vec<u16> = quote.encode_utf16().take(140).collect();
                row["quote"] = String::from_utf16_lossy(&units).into();
            }
        }
        let sql = "SELECT COUNT(*) FROM meeting_segments WHERE meeting_id = ?1 AND source = 'system' AND speaker_label IS NULL";
        let unknown = self.conn.query_row(sql, [meeting], |r| r.get(0))?;
        let sql = "SELECT MAX(confirmed_at) FROM meeting_speakers WHERE meeting_id = ?1";
        let changed = self.conn.query_row(sql, [meeting], |r| r.get(0))?;
        Ok((all, unknown, changed))
    }

    /// `guests`: JSON. `None`: nobody.
    pub fn set_guests(&self, meeting: &str, guests: Option<&str>) -> Result<(), Error> {
        let sql = "UPDATE meetings SET calendar_attendees = ?2 WHERE id = ?1";
        self.conn.execute(sql, params![meeting, guests])?;
        Ok(())
    }

    /// All of them or none. Gives the first id that is not in the meeting.
    pub fn set_enhanced_texts(
        &self,
        meeting: &str,
        all: &[(&str, Option<&str>)],
    ) -> Result<Option<String>, Error> {
        self.together(|db| {
            let sql = "SELECT 1 FROM meeting_segments WHERE id = ?1 AND meeting_id = ?2";
            let mut known = db.conn.prepare_cached(sql)?;
            for (id, _) in all {
                if !known.exists([id, meeting])? {
                    return Ok(Some((*id).into()));
                }
            }
            let sql = "UPDATE meeting_segments SET enhanced_text = ?2 WHERE id = ?1";
            let mut change = db.conn.prepare_cached(sql)?;
            for (id, text) in all {
                change.execute(params![id, text])?;
            }
            Ok(None)
        })
    }

    /// The models that the person set up, the default of each kind first.
    pub fn agent_models(&self) -> Result<Vec<Value>, Error> {
        let sql = "SELECT id, provider, model_id, model_name, type, is_default, created_at FROM model_configs
            WHERE ?1 ORDER BY type, is_default DESC, created_at DESC";
        self.rows(sql, [1])
    }
}
