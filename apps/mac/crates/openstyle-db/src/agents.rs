//! The rows as the tools of the agents give them: each column with its name, as the routes of the Electron app.
use crate::{Db, Error};
use rusqlite::{Params, Row, params_from_iter, types::ValueRef};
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
}
