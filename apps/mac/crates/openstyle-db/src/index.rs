//! The index of the search: the pieces of each meeting, their words (FTS5) and their vectors (`vec0`), as
//! `vec-store.ts`, `fts.ts` and `indexer.ts` of the Electron app write them. The index holds no text.

use crate::{Db, Error};
use rusqlite::{OptionalExtension, Row, params, params_from_iter, types::Value};

/// Meetings in one question to `vec0`. The caller asks more than once for more.
pub const MOST_MEETINGS: usize = 500;

pub struct NewPiece {
    /// The row that stays, because its text is the same. Else `vector` makes a new one.
    pub id: Option<i64>,
    pub kind: &'static str,
    /// As JSON.
    pub segments: String,
    pub start: i64,
    pub end: Option<i64>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub tokens: i64,
    pub hash: String,
    pub text: String,
    pub vector: Vec<i8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub id: i64,
    pub meeting: String,
    pub ordinal: i64,
    pub kind: String,
    /// As JSON.
    pub segments: String,
    pub start: i64,
    pub end: Option<i64>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    /// Where the meeting is now. Empty: in no folder.
    pub folder: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IndexState {
    pub model: String,
    pub source_hash: String,
    pub folder: String,
    pub pieces: i64,
    pub at: i64,
    pub error: Option<String>,
    pub attempts: i64,
}

#[derive(Default)]
pub struct Find<'a> {
    /// Empty: of any model. Only for the words.
    pub model: &'a str,
    pub count: usize,
    /// Only these meetings.
    pub only: Option<&'a [String]>,
    pub not: &'a [String],
}

const PIECE: &str = "c.id, c.meeting_id, c.ordinal, c.kind, c.segment_ids, c.char_start, c.char_end, c.start_ms, \
    c.end_ms, COALESCE(m.folder_id, '')";

fn piece(r: &Row) -> rusqlite::Result<Piece> {
    Ok(Piece {
        id: r.get(0)?,
        meeting: r.get(1)?,
        ordinal: r.get(2)?,
        kind: r.get(3)?,
        segments: r.get(4)?,
        start: r.get(5)?,
        end: r.get(6)?,
        start_ms: r.get(7)?,
        end_ms: r.get(8)?,
        folder: r.get(9)?,
    })
}

fn bytes(vector: &[i8]) -> Vec<u8> {
    vector.iter().map(|x| *x as u8).collect()
}

fn json(all: &[String]) -> String {
    serde_json::to_string(all).unwrap_or_default()
}

/// Another meeting of the same folder.
#[derive(Clone, Debug)]
pub struct Other {
    pub id: String,
    pub at: Option<i64>,
    pub day: Option<String>,
    pub is_later: bool,
}

impl Db {
    pub fn index_state(&self, meeting: &str) -> Result<Option<IndexState>, Error> {
        let sql = "SELECT model_id, source_hash, folder_key, chunk_count, indexed_at, error_kind, attempts
            FROM meeting_index_state WHERE meeting_id = ?1";
        let row = |r: &Row| {
            Ok(IndexState {
                model: r.get(0)?,
                source_hash: r.get(1)?,
                folder: r.get(2)?,
                pieces: r.get(3)?,
                at: r.get(4)?,
                error: r.get(5)?,
                attempts: r.get(6)?,
            })
        };
        Ok(self.conn.query_row(sql, [meeting], row).optional()?)
    }

    /// Each row with the hash of its text, in the order of the meeting.
    pub fn piece_hashes(&self, meeting: &str, model: &str) -> Result<Vec<(i64, String)>, Error> {
        let sql = "SELECT id, text_hash FROM meeting_chunks WHERE meeting_id = ?1 AND model_id = ?2 ORDER BY ordinal";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([meeting, model], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// All rows of one meeting at once, or none. The caller holds the database since it read the texts.
    pub fn write_index(
        &self,
        meeting: &str,
        model: &str,
        source_hash: &str,
        now: i64,
        pieces: &[NewPiece],
    ) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        let sql = "SELECT COALESCE(title, ''), COALESCE(folder_id, '') FROM meetings WHERE id = ?1";
        let (title, folder): (String, String) =
            tx.query_row(sql, [meeting], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let keep: Vec<i64> = pieces.iter().filter_map(|p| p.id).collect();
        // The trigger of the table puts each deleted id into `meeting_chunk_gc`.
        tx.execute(
            "DELETE FROM meeting_chunks WHERE meeting_id = ?1
                AND (model_id != ?2 OR id NOT IN (SELECT value FROM json_each(?3)))",
            params![
                meeting,
                model,
                serde_json::to_string(&keep).unwrap_or_default()
            ],
        )?;
        for (ordinal, p) in pieces.iter().enumerate() {
            let ordinal = ordinal as i64;
            let id = if let Some(id) = p.id {
                tx.prepare_cached(
                    "UPDATE meeting_chunks SET ordinal = ?2, segment_ids = ?3, char_start = ?4, char_end = ?5,
                        start_ms = ?6, end_ms = ?7, token_estimate = ?8 WHERE id = ?1",
                )?
                .execute(params![id, ordinal, p.segments, p.start, p.end, p.start_ms, p.end_ms, p.tokens])?;
                id
            } else {
                tx.prepare_cached(
                    "INSERT INTO meeting_chunks (meeting_id, ordinal, segment_ids, char_start, char_end, start_ms,
                        end_ms, token_estimate, text_hash, model_id, created_at, kind)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )?
                .execute(params![
                    meeting, ordinal, p.segments, p.start, p.end, p.start_ms, p.end_ms, p.tokens, p.hash, model,
                    now, p.kind
                ])?;
                let id = tx.last_insert_rowid();
                self.add_vector(id, &folder, bytes(&p.vector), meeting, model)?;
                id
            };
            // A piece that stays too: the title may be another one.
            tx.execute("DELETE FROM meeting_chunks_fts WHERE rowid = ?1", [id])?;
            tx.prepare_cached(
                "INSERT INTO meeting_chunks_fts (rowid, text, title) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![id, p.text, title])?;
        }
        self.move_vectors(&keep, &folder)?;
        self.drain()?;
        tx.execute(
            "INSERT INTO meeting_index_state
                (meeting_id, model_id, source_hash, folder_key, chunk_count, indexed_at, error_kind, attempts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 0)
             ON CONFLICT(meeting_id) DO UPDATE SET model_id = excluded.model_id, source_hash = excluded.source_hash,
                folder_key = excluded.folder_key, chunk_count = excluded.chunk_count,
                indexed_at = excluded.indexed_at, error_kind = NULL, attempts = 0",
            params![meeting, model, source_hash, folder, pieces.len() as i64, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The index of this meeting did not work. An older index stays.
    pub fn fail_index(
        &self,
        meeting: &str,
        model: &str,
        source_hash: &str,
        now: i64,
        kind: &str,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO meeting_index_state
                (meeting_id, model_id, source_hash, folder_key, chunk_count, indexed_at, error_kind, attempts)
             SELECT id, ?2, ?3, COALESCE(folder_id, ''), 0, ?4, ?5, 1 FROM meetings WHERE id = ?1
             ON CONFLICT(meeting_id) DO UPDATE SET model_id = excluded.model_id, source_hash = excluded.source_hash,
                indexed_at = excluded.indexed_at, error_kind = excluded.error_kind,
                attempts = meeting_index_state.attempts + 1",
            params![meeting, model, source_hash, now, kind],
        )?;
        Ok(())
    }

    fn add_vector(
        &self,
        id: i64,
        folder: &str,
        vector: Vec<u8>,
        meeting: &str,
        model: &str,
    ) -> Result<(), Error> {
        let sql =
            "INSERT INTO meeting_chunk_vec (chunk_id, folder_id, embedding, meeting_id, model_id)
            VALUES (?1, ?2, vec_int8(?3), ?4, ?5)";
        self.conn
            .prepare_cached(sql)?
            .execute(params![id, folder, vector, meeting, model])?;
        Ok(())
    }

    /// `vec0` refuses an UPDATE of the folder: delete and insert, with the same vector.
    fn move_vectors(&self, ids: &[i64], folder: &str) -> Result<(), Error> {
        let sql = "SELECT embedding, folder_id, meeting_id, model_id FROM meeting_chunk_vec WHERE chunk_id = ?1";
        for id in ids {
            let row = |r: &Row| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                ))
            };
            let found: Option<(_, _, String, String)> = self
                .conn
                .prepare_cached(sql)?
                .query_row([id], row)
                .optional()?;
            let Some((vector, _, meeting, model)) = found.filter(|f| f.1 != folder) else {
                continue;
            };
            self.conn
                .execute("DELETE FROM meeting_chunk_vec WHERE chunk_id = ?1", [id])?;
            self.add_vector(*id, folder, vector, &meeting, &model)?;
        }
        Ok(())
    }

    /// The vectors go with the meeting to its folder. Call it in the transaction of the move.
    pub(crate) fn move_index(&self, meeting: &str, folder: &str) -> Result<(), Error> {
        let mut ids = self
            .conn
            .prepare_cached("SELECT id FROM meeting_chunks WHERE meeting_id = ?1")?;
        let ids: Vec<i64> = ids
            .query_map([meeting], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        self.move_vectors(&ids, folder)?;
        let sql = "UPDATE meeting_index_state SET folder_key = ?2 WHERE meeting_id = ?1";
        self.conn.execute(sql, [meeting, folder])?;
        Ok(())
    }

    /// The same, for a meeting whose text did not change.
    pub fn follow_folder(&self, meeting: &str) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        let sql = "SELECT COALESCE(folder_id, '') FROM meetings WHERE id = ?1";
        let folder: Option<String> = tx.query_row(sql, [meeting], |r| r.get(0)).optional()?;
        if let Some(folder) = folder {
            self.move_index(meeting, &folder)?;
        }
        tx.commit()?;
        Ok(())
    }

    fn drain(&self) -> Result<(), Error> {
        let gone = "(SELECT chunk_id FROM meeting_chunk_gc)";
        let mut ids = self
            .conn
            .prepare_cached("SELECT chunk_id FROM meeting_chunk_gc")?;
        let ids: Vec<i64> = ids.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for id in ids {
            self.conn
                .execute("DELETE FROM meeting_chunk_vec WHERE chunk_id = ?1", [id])?;
        }
        self.conn.execute(
            &format!("DELETE FROM meeting_chunks_fts WHERE rowid IN {gone}"),
            [],
        )?;
        self.conn.execute("DELETE FROM meeting_chunk_gc", [])?;
        Ok(())
    }

    /// Words and vectors of the pieces that are gone.
    pub fn clean_index(&self) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        self.drain()?;
        tx.commit()?;
        Ok(())
    }

    /// All that one model made.
    pub fn forget_model(&self, model: &str) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM meeting_chunks WHERE model_id = ?1", [model])?;
        tx.execute(
            "DELETE FROM meeting_index_state WHERE model_id = ?1",
            [model],
        )?;
        self.drain()?;
        tx.commit()?;
        Ok(())
    }

    pub fn vector(&self, id: i64) -> Result<Option<Vec<i8>>, Error> {
        let sql = "SELECT embedding FROM meeting_chunk_vec WHERE chunk_id = ?1";
        let found: Option<Vec<u8>> = self
            .conn
            .prepare_cached(sql)?
            .query_row([id], |r| r.get(0))
            .optional()?;
        Ok(found.map(|v| v.into_iter().map(|x| x as i8).collect()))
    }

    /// The nearest pieces with their distance. `folder`: one only, `vec0` must not get a list of folders.
    pub fn nearest(
        &self,
        vector: &[i8],
        folder: Option<&str>,
        find: &Find,
    ) -> Result<Vec<(i64, String, f64)>, Error> {
        let mut sql = "SELECT chunk_id, meeting_id, distance FROM meeting_chunk_vec
            WHERE embedding MATCH vec_int8(?) AND k = ? AND model_id = ?"
            .to_owned();
        let text = |t: &str| Value::Text(t.into());
        let mut values = vec![
            Value::Blob(bytes(vector)),
            Value::Integer(find.count as i64),
            text(find.model),
        ];
        if let Some(folder) = folder {
            sql += " AND folder_id = ?";
            values.push(text(folder));
        }
        for id in find.not {
            sql += " AND meeting_id != ?";
            values.push(text(id));
        }
        if let Some(only) = find.only {
            if only.is_empty() {
                return Ok(vec![]);
            }
            if only.len() > MOST_MEETINGS {
                return Err(Error::Invalid("Too many meetings in one question."));
            }
            sql += &format!(" AND meeting_id IN ({})", vec!["?"; only.len()].join(", "));
            values.extend(only.iter().map(|id| text(id)));
        }
        sql += " ORDER BY distance";
        let mut rows = self.conn.prepare_cached(&sql)?;
        let rows = rows.query_map(params_from_iter(values), |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The best pieces for the words of `query` (`openstyle_search::query::fts`).
    pub fn with_words(
        &self,
        query: &str,
        folders: Option<&[String]>,
        find: &Find,
    ) -> Result<Vec<Piece>, Error> {
        if query.is_empty() {
            return Ok(vec![]);
        }
        let sql = format!(
            "SELECT {PIECE} FROM meeting_chunks_fts
                JOIN meeting_chunks c ON c.id = meeting_chunks_fts.rowid JOIN meetings m ON m.id = c.meeting_id
              WHERE meeting_chunks_fts MATCH ?1 AND (?2 = '' OR c.model_id = ?2)
                AND (?3 IS NULL OR c.meeting_id IN (SELECT value FROM json_each(?3)))
                AND c.meeting_id NOT IN (SELECT value FROM json_each(?4))
                AND (?5 IS NULL OR COALESCE(m.folder_id, '') IN (SELECT value FROM json_each(?5)))
              ORDER BY bm25(meeting_chunks_fts), c.id LIMIT ?6"
        );
        let values = params![
            query,
            find.model,
            find.only.map(json),
            json(find.not),
            folders.map(json),
            find.count as i64
        ];
        let mut rows = self.conn.prepare_cached(&sql)?;
        let rows = rows.query_map(values, piece)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// `None`: gone, or of another model.
    pub fn piece(&self, id: i64, model: &str) -> Result<Option<Piece>, Error> {
        let sql = format!(
            "SELECT {PIECE} FROM meeting_chunks c JOIN meetings m ON m.id = c.meeting_id
              WHERE c.id = ?1 AND c.model_id = ?2"
        );
        Ok(self
            .conn
            .prepare_cached(&sql)?
            .query_row(params![id, model], piece)
            .optional()?)
    }

    /// Meetings with a text, the newest first, with their state in the index.
    pub fn to_index(&self) -> Result<Vec<(String, String, Option<IndexState>)>, Error> {
        let sql = "SELECT id, COALESCE(folder_id, '') FROM meetings WHERE status NOT IN ('recording', 'transcribing')
            ORDER BY started_at DESC, id";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let rows: Vec<(String, String)> = rows.collect::<Result<_, _>>()?;
        let all = rows.into_iter().map(|(id, folder)| {
            let state = self.index_state(&id)?;
            Ok((id, folder, state))
        });
        all.collect()
    }

    /// Pieces without their words. An older version of the Electron app made only the vectors.
    pub fn has_all_words(&self, meeting: &str) -> Result<bool, Error> {
        let sql = "SELECT NOT EXISTS (SELECT 1 FROM meeting_chunks WHERE meeting_id = ?1
            AND id NOT IN (SELECT rowid FROM meeting_chunks_fts))";
        Ok(self
            .conn
            .prepare_cached(sql)?
            .query_row([meeting], |r| r.get(0))?)
    }

    /// The text that counts now: the corrected one when there is one. `None`: this meeting has no such segment.
    pub fn segment_text(&self, meeting: &str, id: &str) -> Result<Option<String>, Error> {
        let sql = "SELECT COALESCE(NULLIF(enhanced_text, ''), text, '') FROM meeting_segments WHERE id = ?1 AND meeting_id = ?2";
        Ok(self
            .conn
            .prepare_cached(sql)?
            .query_row([id, meeting], |r| r.get(0))
            .optional()?)
    }

    /// The folder and the folders in it. `None`: it is not there.
    pub fn folder_with_inner(&self, id: &str) -> Result<Option<Vec<String>>, Error> {
        let sql = "SELECT id FROM meeting_folders WHERE id = ?1
            UNION ALL SELECT id FROM meeting_folders WHERE parent_id = ?1";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([id], |r| r.get(0))?;
        let all: Vec<String> = rows.collect::<Result<_, _>>()?;
        Ok((!all.is_empty()).then_some(all))
    }

    /// The other meetings of a folder with their time and its date on this Mac, and whether they came after this one.
    /// One without a time counts as earlier.
    pub fn others_in(&self, folder: &str, meeting: &str) -> Result<Vec<Other>, Error> {
        let sql = "SELECT o.id, o.at, date(o.at / 1000.0, 'unixepoch', 'localtime'), COALESCE(o.at > own.at, 0)
            FROM (SELECT id, COALESCE(started_at, created_at) AS at FROM meetings WHERE folder_id = ?1 AND id <> ?2) o,
                 (SELECT COALESCE(started_at, created_at) AS at FROM meetings WHERE id = ?2) own ORDER BY o.id";
        let row = |r: &rusqlite::Row| {
            Ok(Other {
                id: r.get(0)?,
                at: r.get(1)?,
                day: r.get(2)?,
                is_later: r.get(3)?,
            })
        };
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([folder, meeting], row)?
            .collect::<Result<_, _>>()?)
    }

    /// The meetings with one of these tags, and those that started in this time.
    pub fn meetings_with(
        &self,
        tags: &[String],
        time: Option<(i64, i64)>,
    ) -> Result<Vec<String>, Error> {
        let sql = "SELECT id FROM meetings m WHERE (json_array_length(?1) = 0 OR EXISTS (
                SELECT 1 FROM meeting_tags mt JOIN tags t ON t.id = mt.tag_id
                 WHERE mt.meeting_id = m.id AND t.name IN (SELECT value FROM json_each(?1))))
              AND (?2 IS NULL OR COALESCE(started_at, created_at) >= ?2 AND COALESCE(started_at, created_at) < ?3)
            ORDER BY id";
        let (from, to) = time.unzip();
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map(params![json(tags), from, to], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
