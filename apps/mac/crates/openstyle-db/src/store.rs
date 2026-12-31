//! The rows of a dictation: settings, vocabulary, history, and which model is used. The SQL is
//! that of the routes of the Electron app.

use crate::{Db, Error};
use rusqlite::{OptionalExtension, Params, Row, params};
use std::collections::HashMap;

/// One page of a list, newest first, and the number of all rows that fit.
#[derive(Clone, Debug, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vocabulary {
    pub id: i64,
    pub term: String,
    pub notes: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Default)]
pub struct NewHistory {
    pub raw_text: String,
    /// `None` when the cleanup changed nothing.
    pub cleaned_text: Option<String>,
    pub voice_provider: String,
    pub voice_model: String,
    pub llm_provider: Option<String>,
    pub llm_model: Option<String>,
    pub duration_ms: i64,
    pub audio_duration_ms: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub fixes_count: i64,
    /// `model_missing`: the cleanup did not run, because its model is not on this Mac.
    pub cleanup_skipped: Option<String>,
    /// `None`: nobody knows it. The Electron app looks for it later.
    pub language: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct History {
    pub id: i64,
    pub raw_text: String,
    pub cleaned_text: Option<String>,
    pub voice_provider: String,
    pub voice_model: String,
    pub llm_provider: Option<String>,
    pub llm_model: Option<String>,
    pub duration_ms: i64,
    pub audio_duration_ms: i64,
    pub fixes_count: i64,
    pub cleanup_skipped: Option<String>,
    pub language: Option<String>,
    /// UTC, `YYYY-MM-DD HH:MM:SS`.
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub provider: String,
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub base_url: String,
    pub key: Option<String>,
}

fn term(text: &str) -> Result<&str, Error> {
    let text = text.trim();
    match text.encode_utf16().count() {
        0 => Err(Error::Invalid("Write a term.")),
        1..=200 => Ok(text),
        _ => Err(Error::Invalid("The term is longer than 200 characters.")),
    }
}

fn notes(text: Option<&str>) -> Result<Option<&str>, Error> {
    let text = text.map(str::trim).filter(|t| !t.is_empty());
    if text.is_some_and(|t| t.encode_utf16().count() > 2000) {
        return Err(Error::Invalid("The note is longer than 2000 characters."));
    }
    Ok(text)
}

/// The term is unique, and the text of SQLite does not help a person.
fn duplicate(error: rusqlite::Error) -> Error {
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::ConstraintViolation) => {
            Error::Invalid("The vocabulary already has this term.")
        }
        _ => error.into(),
    }
}

impl Db {
    pub fn setting(&self, key: &str) -> Result<Option<String>, Error> {
        let mut query = self
            .conn
            .prepare_cached("SELECT value FROM settings WHERE key = ?1")?;
        Ok(query.query_row([key], |r| r.get(0)).optional()?)
    }

    pub fn settings(&self) -> Result<HashMap<String, String>, Error> {
        let mut query = self
            .conn
            .prepare_cached("SELECT key, value FROM settings")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// `None` removes the row: the default of the app counts again.
    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<(), Error> {
        match value {
            None => self
                .conn
                .execute("DELETE FROM settings WHERE key = ?1", [key])?,
            Some(value) => self.conn.execute(
                "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, datetime('now'))
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = datetime('now')",
                [key, value],
            )?,
        };
        Ok(())
    }

    fn page<T>(
        &self,
        table: &str,
        filter: &str,
        values: impl Params + Clone,
        (limit, offset): (u32, u32),
        row: fn(&Row) -> rusqlite::Result<T>,
    ) -> Result<Page<T>, Error> {
        let limit = limit.clamp(1, 200);
        // Two rows of one second: the newer one first.
        let sql = format!(
            "SELECT * FROM {table} {filter} ORDER BY created_at DESC, id DESC LIMIT {limit} OFFSET {offset}"
        );
        let mut query = self.conn.prepare_cached(&sql)?;
        let items = query.query_map(values.clone(), row)?;
        let items = items.collect::<Result<_, _>>()?;
        let sql = format!("SELECT count(*) FROM {table} {filter}");
        let total = self
            .conn
            .prepare_cached(&sql)?
            .query_row(values, |r| r.get(0))?;
        Ok(Page { items, total })
    }

    pub fn vocabulary(&self, search: &str, page: (u32, u32)) -> Result<Page<Vocabulary>, Error> {
        let row = |r: &Row| {
            Ok(Vocabulary {
                id: r.get("id")?,
                term: r.get("term")?,
                notes: r.get("notes")?,
                created_at: r.get("created_at")?,
                updated_at: r.get("updated_at")?,
            })
        };
        match search.trim() {
            "" => self.page("vocabulary", "", [], page, row),
            text => {
                let filter = "WHERE (term LIKE ?1 OR notes LIKE ?1)";
                self.page("vocabulary", filter, [format!("%{text}%")], page, row)
            }
        }
    }

    /// For the speech engine: the longest term first, because an engine takes only a part.
    /// With their notes, the longest first.
    pub fn vocabulary_terms(&self) -> Result<Vec<(String, Option<String>)>, Error> {
        let sql = "SELECT term, notes FROM vocabulary ORDER BY length(term) DESC, created_at DESC";
        let mut query = self.conn.prepare_cached(sql)?;
        let terms = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(terms.collect::<Result<_, _>>()?)
    }

    pub fn add_vocabulary(&self, text: &str, note: Option<&str>) -> Result<i64, Error> {
        let sql = "INSERT INTO vocabulary (term, notes) VALUES (?1, ?2)";
        self.conn
            .execute(sql, params![term(text)?, notes(note)?])
            .map_err(duplicate)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// `None` keeps what is there. An empty note removes the note. False when the row does not exist.
    pub fn change_vocabulary(
        &self,
        id: i64,
        text: Option<&str>,
        note: Option<&str>,
    ) -> Result<bool, Error> {
        let text = text.map(term).transpose()?;
        let sql = "UPDATE vocabulary SET term = coalesce(?1, term),
                     notes = CASE WHEN ?2 THEN ?3 ELSE notes END, updated_at = datetime('now')
                   WHERE id = ?4";
        let changed = self
            .conn
            .execute(sql, params![text, note.is_some(), notes(note)?, id])
            .map_err(duplicate)?;
        Ok(changed > 0)
    }

    /// The number of rows that are gone.
    pub fn remove_vocabulary(&mut self, ids: &[i64]) -> Result<u32, Error> {
        let tx = self.conn.transaction()?;
        let mut removed = 0;
        for id in ids {
            removed += tx.execute("DELETE FROM vocabulary WHERE id = ?1", [id])? as u32;
        }
        tx.commit()?;
        Ok(removed)
    }

    /// `None` when the person paused the history.
    pub fn save_history(&self, h: &NewHistory) -> Result<Option<i64>, Error> {
        if self.setting("history_paused")?.as_deref() == Some("true") {
            return Ok(None);
        }
        self.conn
            .prepare_cached(
                "INSERT INTO transcription_history
                   (raw_text, cleaned_text, voice_provider, voice_model, llm_provider, llm_model,
                    duration_ms, audio_duration_ms, input_tokens, output_tokens, fixes_count, cleanup_skipped, language)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?
            .execute(params![
                h.raw_text,
                h.cleaned_text,
                h.voice_provider,
                h.voice_model,
                h.llm_provider,
                h.llm_model,
                h.duration_ms,
                h.audio_duration_ms,
                h.input_tokens,
                h.output_tokens,
                h.fixes_count,
                h.cleanup_skipped,
                h.language,
            ])?;
        Ok(Some(self.conn.last_insert_rowid()))
    }

    /// Removes what is older than the days that the person set. No setting: nothing.
    pub fn purge_history(&self) -> Result<usize, Error> {
        let days = self.setting("history_retention_days")?;
        // Digits only: "+1" is no number of days, and a wrong one deletes data.
        let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
        let days = days.as_deref().map(str::trim).filter(|d| digits(d));
        let days = days.and_then(|d| d.parse::<u32>().ok());
        let Some(days) = days.filter(|d| (1..=3650).contains(d)) else {
            return Ok(0);
        };
        let sql = "DELETE FROM transcription_history WHERE created_at < datetime('now', ?1)";
        Ok(self.conn.execute(sql, [format!("-{days} days")])?)
    }

    /// The same dictations as `purge_history` removes.
    pub fn older_than(&self, days: u32) -> Result<u32, Error> {
        let sql =
            "SELECT count(*) FROM transcription_history WHERE created_at < datetime('now', ?1)";
        let days = format!("-{days} days");
        Ok(self.conn.query_row(sql, [days], |r| r.get(0))?)
    }

    pub fn clear_history(&self) -> Result<u32, Error> {
        let gone = self.conn.execute("DELETE FROM transcription_history", [])?;
        Ok(gone as u32)
    }

    /// `since`: UTC, `YYYY-MM-DD HH:MM:SS`.
    pub fn history(
        &self,
        search: &str,
        since: Option<&str>,
        page: (u32, u32),
    ) -> Result<Page<History>, Error> {
        const TABLE: &str = "transcription_history";
        let row = |r: &Row| {
            Ok(History {
                id: r.get("id")?,
                raw_text: r.get("raw_text")?,
                cleaned_text: r.get("cleaned_text")?,
                voice_provider: r.get("voice_provider")?,
                voice_model: r.get("voice_model")?,
                llm_provider: r.get("llm_provider")?,
                llm_model: r.get("llm_model")?,
                duration_ms: r.get("duration_ms")?,
                audio_duration_ms: r.get("audio_duration_ms")?,
                fixes_count: r.get("fixes_count")?,
                cleanup_skipped: r.get("cleanup_skipped")?,
                language: r.get("language")?,
                created_at: r.get("created_at")?,
            })
        };
        // An empty text is before each time.
        const SINCE: &str = "WHERE created_at >= ?1";
        let (text, since) = (search.trim(), since.unwrap_or_default().to_owned());
        match text.chars().count() {
            0 => self.page(TABLE, SINCE, [since], page, row),
            // The trigram index needs three characters.
            1..3 => {
                let filter = format!(
                    "{SINCE} AND (raw_text LIKE ?2 OR cleaned_text LIKE ?2 OR voice_model LIKE ?2)"
                );
                self.page(TABLE, &filter, [since, format!("%{text}%")], page, row)
            }
            _ => {
                let filter = format!(
                    "{SINCE} AND id IN (SELECT rowid FROM transcription_history_fts WHERE transcription_history_fts MATCH ?2)"
                );
                let phrase = format!("\"{}\"", text.replace('"', "\"\""));
                self.page(TABLE, &filter, [since, phrase], page, row)
            }
        }
    }

    pub fn remove_history(&self, id: i64) -> Result<bool, Error> {
        let sql = "DELETE FROM transcription_history WHERE id = ?1";
        Ok(self.conn.execute(sql, [id])? == 1)
    }

    /// `kind`: `voice` or `llm`.
    pub fn default_model(&self, kind: &str) -> Result<Option<Model>, Error> {
        let sql = "SELECT provider, model_id, model_name FROM model_configs WHERE type = ?1 AND is_default = 1 LIMIT 1";
        let mut query = self.conn.prepare_cached(sql)?;
        let model = query.query_row([kind], |r| {
            Ok(Model {
                provider: r.get(0)?,
                id: r.get(1)?,
                name: r.get(2)?,
            })
        });
        Ok(model.optional()?)
    }

    pub fn set_default_model(&mut self, kind: &str, model: &Model) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE model_configs SET is_default = 0 WHERE type = ?1",
            [kind],
        )?;
        tx.execute(
            "INSERT INTO model_configs (provider, model_id, model_name, type, is_default)
             VALUES (?1, ?2, ?3, ?4, 1)
             ON CONFLICT(provider, model_id, type)
             DO UPDATE SET model_name = excluded.model_name, is_default = 1",
            [&model.provider, &model.id, &model.name, kind],
        )?;
        Ok(tx.commit()?)
    }

    pub fn server(&self, id: &str) -> Result<Option<Server>, Error> {
        let sql = "SELECT base_url, api_key FROM own_servers WHERE id = ?1";
        let mut query = self.conn.prepare_cached(sql)?;
        let server = query.query_row([id], |r| {
            Ok(Server {
                base_url: r.get(0)?,
                key: r.get(1)?,
            })
        });
        Ok(server.optional()?)
    }

    /// The oldest first.
    pub fn servers(&self) -> Result<Vec<(String, Server)>, Error> {
        let sql = "SELECT id, base_url, api_key FROM own_servers ORDER BY created_at, rowid";
        let mut query = self.conn.prepare_cached(sql)?;
        let rows = query.query_map([], |r| {
            let (base_url, key) = (r.get(1)?, r.get(2)?);
            Ok((r.get(0)?, Server { base_url, key }))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Also takes its models out of the choices. The id has a `_`, so LIKE does not fit here.
    pub fn remove_server(&mut self, id: &str) -> Result<bool, Error> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM model_configs WHERE substr(model_id, 1, length(?1)) = ?1",
            [format!("server/{id}/")],
        )?;
        let gone = tx.execute("DELETE FROM own_servers WHERE id = ?1", [id])? == 1;
        tx.commit()?;
        Ok(gone)
    }

    /// The server with this `key`: the address in one form, so that `localhost` and `127.0.0.1` are one
    /// server.
    pub fn server_with(&self, key: &str) -> Result<Option<String>, Error> {
        let sql = "SELECT id FROM own_servers WHERE server_key = ?1";
        Ok(self.conn.query_row(sql, [key], |r| r.get(0)).optional()?)
    }

    /// An id that no server had before.
    pub fn new_server_id(&self) -> Result<String, Error> {
        let sql = "SELECT 'srv_' || lower(hex(randomblob(16)))";
        self.unused_server_id(|| self.conn.query_row(sql, [], |r| r.get(0)))
    }

    /// Asks for ids until no server has it. The id is also the name of its key in the Keychain, so a
    /// second server with the same id would take the key of the first.
    fn unused_server_id(
        &self,
        mut next: impl FnMut() -> rusqlite::Result<String>,
    ) -> Result<String, Error> {
        loop {
            let id = next()?;
            if self.server(&id)?.is_none() {
                return Ok(id);
            }
        }
    }

    pub fn add_server(&self, id: &str, base_url: &str, key: &str) -> Result<(), Error> {
        let sql = "INSERT INTO own_servers (id, base_url, server_key) VALUES (?1, ?2, ?3)";
        self.conn.execute(sql, [id, base_url, key])?;
        Ok(())
    }

    /// The key that the Electron app stored. This app only reads this table.
    pub fn api_key(&self, provider: &str) -> Result<Option<String>, Error> {
        let sql = "SELECT key FROM api_keys WHERE provider = ?1";
        let mut query = self.conn.prepare_cached(sql)?;
        Ok(query.query_row([provider], |r| r.get(0)).optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_server_never_gets_the_id_of_another_one() {
        let dir = tempfile::tempdir().unwrap();
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        let db = Db::open_or_create(dir.path(), vec0.as_ref()).unwrap();
        db.add_server("srv_a", "http://a", "http://a").unwrap();
        db.add_server("srv_b", "http://b", "http://b").unwrap();
        let mut ids = ["srv_a", "srv_b", "srv_a", "srv_c", "srv_d"].into_iter();
        let id = db.unused_server_id(|| Ok(ids.next().unwrap().into()));
        assert_eq!(id.unwrap(), "srv_c");
        let id = db.new_server_id().unwrap();
        assert!(id.len() == 36 && id != db.new_server_id().unwrap(), "{id}");
    }
}
