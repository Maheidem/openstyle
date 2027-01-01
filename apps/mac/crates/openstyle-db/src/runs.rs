//! The runs of the language models: each run with its steps and calls, and what each call changed
//! (`llm/recorder.ts`). The page that shows the calls reads these rows.
//!
//! A record that cannot be written never stops the work, so the caller only logs the errors of here.

use crate::{Db, Error};
use openstyle_model::secrets::{hide, is_secret};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde_json::{Map, Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

/// In UTF-16 units, as JavaScript counts.
const LONGEST: usize = 500_000;

fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| t.as_millis() as i64)
}

/// A huge text is cut, and its end says so.
fn cut(text: &str) -> String {
    // A text has at least as many bytes as units.
    if text.len() <= LONGEST {
        return text.into();
    }
    let all: usize = text.chars().map(char::len_utf16).sum();
    if all <= LONGEST {
        return text.into();
    }
    let mut units = 0;
    let end = text.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > LONGEST
    });
    let end = end.map_or(text.len(), |(at, _)| at);
    format!("{}\n[cut: {} characters]", &text[..end], all - LONGEST)
}

fn json_or_null(value: Option<&Value>) -> Option<String> {
    value.filter(|v| !v.is_null()).map(clean)
}

/// JSON without secrets. It stays JSON.
fn clean(value: &Value) -> String {
    cut(&masked(value, usize::MAX).to_string())
}

/// The same for an answer, which can be any text. Without a secret it stays letter by letter.
fn clean_text(text: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return reason(text);
    };
    match masked(&value, usize::MAX) {
        same if same == value => cut(text),
        other => cut(&other.to_string()),
    }
}

/// Without keys: nobody may find one in the database. It looks at `levels` levels below this one.
fn masked(value: &Value, levels: usize) -> Value {
    let below = |v: &Value| match levels {
        0 => json!("[max depth]"),
        _ => masked(v, levels - 1),
    };
    let secret = |key: &str| {
        // These two are the texts of the Electron app.
        match key.eq_ignore_ascii_case("authorization") {
            true => Some(json!("Bearer ***")),
            false => is_secret(key).then(|| json!("***")),
        }
    };
    match value {
        Value::Array(all) => all.iter().map(below).collect(),
        Value::Object(all) => {
            // A dropped setting has its name and its value in two fields.
            let named = all.get("name").and_then(Value::as_str);
            let named = named.is_some_and(is_secret);
            let one = |(key, v): (&String, &Value)| {
                let own = secret(key)
                    .or_else(|| (named && key == "value").then(|| json!("***")))
                    .unwrap_or_else(|| below(v));
                (hide(key), own)
            };
            Value::Object(all.iter().map(one).collect::<Map<_, _>>())
        }
        Value::String(text) => hide(text).into(),
        other => other.clone(),
    }
}

/// The text of a fault. A server can have written anything into it.
fn reason(text: &str) -> String {
    cut(&hide(text))
}

#[derive(Clone, Debug)]
pub struct NewRun {
    /// Also the name of its checkpoints.
    pub id: String,
    /// `meeting`, `folder` or `dictation`.
    pub scope: String,
    pub scope_id: String,
    pub kind: String,
    /// `auto`, `button` or `chat`.
    pub started_by: String,
    pub graph_version: i64,
    pub started_at: i64,
}

/// How a run ended.
#[derive(Clone, Debug, Default)]
pub struct End {
    pub status: String,
    pub error: Option<Fault>,
    pub result: Option<Value>,
    /// Calls without a row.
    pub lost: i64,
    pub at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fault {
    pub kind: String,
    pub detail: String,
}

/// `None`: the provider did not say it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub reasoning: Option<i64>,
    pub cached: Option<i64>,
    /// Anthropic asks more for these.
    pub cache_write: Option<i64>,
}

/// One call, after its end.
#[derive(Clone, Debug, Default)]
pub struct Call {
    pub run: String,
    /// The key of the unit: `chunk:3`, `chunk:3/0`.
    pub step: String,
    pub node: String,
    pub retry_reason: Option<String>,
    pub provider: Option<String>,
    pub requested: Option<String>,
    pub served: Option<String>,
    /// With the system text in front.
    pub messages: Value,
    pub schema: (String, i64, Value),
    pub params: Value,
    pub raw: Option<String>,
    pub parsed: Option<Value>,
    pub reasoning_chars: Option<i64>,
    pub finish: Option<String>,
    pub finish_raw: Option<String>,
    pub usage: Usage,
    pub queued_ms: Option<i64>,
    pub latency_ms: Option<i64>,
    pub error: Option<Fault>,
    pub started_at: i64,
    pub finished_at: i64,
}

/// A good call that a run can use again after a stop in the middle.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub id: i64,
    pub attempt: i64,
    pub parsed: Value,
    pub finish_raw: String,
    pub usage: Usage,
    pub requested: String,
    pub served: Option<String>,
}

/// What the app did with one entry of an answer.
#[derive(Clone, Debug)]
pub struct Link {
    pub target: String,
    pub target_id: String,
    pub seq: i64,
    pub applied: bool,
    pub reason: Option<String>,
    pub text: Option<String>,
    pub verdict: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub id: String,
    pub scope: String,
    pub scope_id: String,
    pub kind: String,
    pub started_by: String,
    pub status: String,
    pub graph_version: i64,
    pub input_hash: Option<String>,
    pub resume_count: i64,
    pub error: Option<Fault>,
}

const RUN: &str =
    "id, scope, scope_id, kind, started_by, status, graph_version, input_hash, resume_count,
    error_kind, error_detail";

fn run(r: &Row) -> rusqlite::Result<Run> {
    let kind: Option<String> = r.get(9)?;
    let detail: Option<String> = r.get(10)?;
    Ok(Run {
        id: r.get(0)?,
        scope: r.get(1)?,
        scope_id: r.get(2)?,
        kind: r.get(3)?,
        started_by: r.get(4)?,
        status: r.get(5)?,
        graph_version: r.get(6)?,
        input_hash: r.get(7)?,
        resume_count: r.get(8)?,
        error: kind.map(|kind| Fault {
            kind,
            detail: detail.unwrap_or_default(),
        }),
    })
}

fn delete_checkpoints(tx: &Transaction, run: &str) -> rusqlite::Result<()> {
    for table in ["llm_checkpoint_writes", "llm_checkpoints"] {
        tx.execute(&format!("DELETE FROM {table} WHERE thread_id = ?1"), [run])?;
    }
    Ok(())
}

impl Db {
    /// False: the meeting is gone. A new run takes the place of older ones of the same kind that were
    /// interrupted.
    pub fn start_run(&mut self, r: &NewRun) -> Result<bool, Error> {
        let tx = self.conn.transaction()?;
        let added = tx.execute(
            "INSERT INTO llm_runs (id, scope, scope_id, meeting_id, kind, started_by, status, graph_version,
               resume_count, lost_records, started_at, updated_at)
             VALUES (?1, ?2, ?3, CASE ?2 WHEN 'meeting' THEN ?3 END, ?4, ?5, 'running', ?6, 0, 0, ?7, ?7)",
            params![r.id, r.scope, r.scope_id, r.kind, r.started_by, r.graph_version, r.started_at],
        );
        if let Err(rusqlite::Error::SqliteFailure(_, Some(text))) = &added
            && text.contains("FOREIGN KEY")
        {
            return Ok(false);
        }
        added?;
        let older: Vec<String> = {
            let mut query = tx.prepare(
                "SELECT id FROM llm_runs WHERE scope = ?1 AND scope_id = ?2 AND kind = ?3
                   AND status = 'interrupted' AND id <> ?4",
            )?;
            let rows = query.query_map([&r.scope, &r.scope_id, &r.kind, &r.id], |r| r.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        for id in older {
            tx.execute(
                "UPDATE llm_runs SET status = 'cancelled', updated_at = ?2, finished_at = ?2 WHERE id = ?1",
                params![id, r.started_at],
            )?;
            delete_checkpoints(&tx, &id)?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn finish_run(&self, id: &str, end: &End) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE llm_runs SET status = ?2, error_kind = ?3, error_detail = ?4, result_json = ?5,
               lost_records = ?6, finished_at = ?7, updated_at = ?7 WHERE id = ?1",
            params![
                id,
                end.status,
                end.error.as_ref().map(|e| &e.kind),
                end.error.as_ref().map(|e| reason(&e.detail)),
                json_or_null(end.result.as_ref()),
                end.lost,
                end.at,
            ],
        )?;
        Ok(())
    }

    /// The end of a run with all that belongs to it, or nothing of it: its state, its open steps, the mark of
    /// the meeting that was enhanced, and its save point.
    pub fn close_run(
        &self,
        id: &str,
        end: &End,
        open: &Fault,
        enhanced: Option<&str>,
    ) -> Result<(), Error> {
        let tx = self.conn.unchecked_transaction()?;
        self.finish_run(id, end)?;
        self.close_steps(id, "failed", Some(open))?;
        if let Some(meeting) = enhanced {
            self.set_enhanced(meeting, end.at)?;
        }
        delete_checkpoints(&tx, id)?;
        tx.commit()?;
        Ok(())
    }

    /// What the run read, so that a later start knows whether the meeting changed.
    pub fn set_input_hash(&self, id: &str, hash: &str) -> Result<(), Error> {
        let sql = "UPDATE llm_runs SET input_hash = ?2 WHERE id = ?1";
        self.conn.execute(sql, [id, hash])?;
        Ok(())
    }

    pub fn resume_run(&self, id: &str) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE llm_runs SET status = 'running', resume_count = resume_count + 1, updated_at = ?2,
               finished_at = NULL WHERE id = ?1",
            params![id, now()],
        )?;
        Ok(())
    }

    /// A step that comes again keeps its place and its count.
    pub fn start_step(&self, run: &str, key: &str, node: &str) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO llm_run_steps (run_id, step_key, node, seq, status, attempts, started_at)
             VALUES (?1, ?2, ?3, (SELECT COALESCE(MAX(seq), 0) + 1 FROM llm_run_steps WHERE run_id = ?1),
               'running', 0, ?4)
             ON CONFLICT(run_id, step_key) DO UPDATE SET status = 'running', error_kind = NULL,
               error_detail = NULL, finished_at = NULL",
            params![run, key, node, now()],
        )?;
        Ok(())
    }

    /// Before each request. `chunk:3/0` also counts for the step `chunk:3`.
    pub fn start_attempt(&self, run: &str, key: &str) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE llm_run_steps SET attempts = attempts + 1 WHERE run_id = ?1
               AND (step_key = ?2 OR substr(?2, 1, length(step_key) + 1) = step_key || '/')",
            [run, key],
        )?;
        Ok(())
    }

    pub fn finish_step(
        &self,
        run: &str,
        key: &str,
        status: &str,
        error: Option<&Fault>,
    ) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE llm_run_steps SET status = ?3, error_kind = ?4, error_detail = ?5, finished_at = ?6
             WHERE run_id = ?1 AND step_key = ?2",
            params![run, key, status, error.map(|e| &e.kind), error.map(|e| reason(&e.detail)), now()],
        )?;
        Ok(())
    }

    /// The id of the row, and which try of its step it is. `None`: the run is gone.
    pub fn add_call(&self, c: &Call) -> Result<Option<(i64, i64)>, Error> {
        let mut params = masked(&c.params, 12);
        if let (Some(count), Some(all)) = (c.usage.cache_write, params.as_object_mut()) {
            all.insert("cache_write_tokens".into(), count.into());
        }
        let (name, version, schema) = &c.schema;
        let count = self.conn.execute(
            "INSERT INTO llm_calls (run_id, scope, scope_id, step_key, node, attempt, retry_reason, provider,
               requested_model, served_model, messages_json, schema_name, schema_version, schema_json,
               params_json, raw_text, parsed_json, finish_unified, finish_raw, input_tokens, output_tokens,
               reasoning_tokens, cached_tokens, reasoning_chars, queued_ms, latency_ms, error_kind,
               error_detail, started_at, finished_at)
             SELECT r.id, r.scope, r.scope_id, ?2, ?3,
               (SELECT count(*) FROM llm_calls x WHERE x.run_id = r.id AND x.step_key = ?2) + 1,
               ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22,
               ?23, ?24, ?25, ?26, ?27
             FROM llm_runs r WHERE r.id = ?1",
            params![
                c.run,
                c.step,
                c.node,
                c.retry_reason,
                c.provider,
                c.requested.as_deref().map(hide),
                c.served.as_deref().map(hide),
                clean(&c.messages),
                name,
                version,
                clean(schema),
                cut(&params.to_string()),
                c.raw.as_deref().map(clean_text),
                json_or_null(c.parsed.as_ref()),
                c.finish,
                c.finish_raw.as_deref().map(reason),
                c.usage.input,
                c.usage.output,
                c.usage.reasoning,
                c.usage.cached,
                c.reasoning_chars,
                c.queued_ms,
                c.latency_ms,
                c.error.as_ref().map(|e| &e.kind),
                c.error.as_ref().map(|e| reason(&e.detail)),
                c.started_at,
                c.finished_at,
            ],
        )?;
        if count == 0 {
            return Ok(None);
        }
        let id = self.conn.last_insert_rowid();
        let sql = "SELECT attempt FROM llm_calls WHERE id = ?1";
        let attempt = self.conn.query_row(sql, [id], |r| r.get(0))?;
        Ok(Some((id, attempt)))
    }

    /// The newest good call of a unit. An answer that was cut does not count, and neither does one that lost a
    /// part which looked like a secret: that mark must not get into a transcript.
    pub fn finished_call(&self, run: &str, key: &str) -> Result<Option<Done>, Error> {
        let sql = "SELECT id, attempt, parsed_json, finish_raw, input_tokens, output_tokens, reasoning_tokens,
               cached_tokens, requested_model, served_model, params_json
             FROM llm_calls WHERE run_id = ?1 AND step_key = ?2 AND error_kind IS NULL
             ORDER BY id DESC LIMIT 1";
        let row = self.conn.query_row(sql, [run, key], |r| {
            let texts: (Option<String>, Option<String>, String) =
                (r.get(2)?, r.get(3)?, r.get(10)?);
            let usage = Usage {
                input: r.get(4)?,
                output: r.get(5)?,
                reasoning: r.get(6)?,
                cached: r.get(7)?,
                cache_write: None,
            };
            let requested: Option<String> = r.get(8)?;
            let (id, attempt, served) = (r.get(0)?, r.get(1)?, r.get(9)?);
            Ok((texts, usage, requested, id, attempt, served))
        });
        let Some(((parsed, finish_raw, params), usage, requested, id, attempt, served)) =
            row.optional()?
        else {
            return Ok(None);
        };
        let read = |text: &str| serde_json::from_str::<Value>(text).ok();
        Ok((|| {
            read(&params)?;
            let parsed = parsed.filter(|p| !p.contains("[key]"));
            Some(Done {
                id,
                attempt,
                parsed: read(&parsed?)?,
                finish_raw: finish_raw?,
                usage,
                requested: requested.unwrap_or_default(),
                served,
            })
        })())
    }

    /// Call it inside the transaction that changes the meeting, so that both are there or none.
    pub fn link_call(tx: &Transaction, call: i64, l: &Link) -> Result<(), Error> {
        tx.execute(
            "INSERT INTO llm_call_links (call_id, scope, scope_id, target_type, target_id, seq, outcome, reason,
               applied_text, verdict_json, created_at)
             SELECT c.id, c.scope, c.scope_id, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9 FROM llm_calls c WHERE c.id = ?1
             ON CONFLICT(call_id, target_type, target_id, seq) DO UPDATE SET outcome = excluded.outcome,
               reason = excluded.reason, applied_text = excluded.applied_text,
               verdict_json = excluded.verdict_json, created_at = excluded.created_at",
            params![
                call,
                l.target,
                l.target_id,
                l.seq,
                if l.applied { "applied" } else { "dropped" },
                l.reason,
                l.text,
                json_or_null(l.verdict.as_ref()),
                now(),
            ],
        )?;
        Ok(())
    }

    pub fn run(&self, id: &str) -> Result<Option<Run>, Error> {
        let sql = format!("SELECT {RUN} FROM llm_runs WHERE id = ?1");
        Ok(self.conn.query_row(&sql, [id], run).optional()?)
    }

    /// The newest run of Enhance or Summarize for this meeting.
    pub fn last_run(&self, meeting: &str) -> Result<Option<Run>, Error> {
        let sql = format!(
            "SELECT {RUN} FROM llm_runs WHERE scope = 'meeting' AND scope_id = ?1
               AND kind IN ('enhance', 'summarize') ORDER BY started_at DESC, rowid DESC LIMIT 1"
        );
        Ok(self.conn.query_row(&sql, [meeting], run).optional()?)
    }

    /// The newest run of this meeting that can go on.
    pub fn interrupted_run(&self, meeting: &str) -> Result<Option<Run>, Error> {
        let sql = format!(
            "SELECT {RUN} FROM llm_runs WHERE scope = 'meeting' AND scope_id = ?1 AND status = 'interrupted'
               AND kind IN ('enhance', 'summarize') ORDER BY started_at DESC, rowid DESC LIMIT 1"
        );
        Ok(self.conn.query_row(&sql, [meeting], run).optional()?)
    }

    /// The first step of a run that failed, or failed in parts.
    pub fn first_fault(&self, run: &str) -> Result<Option<Fault>, Error> {
        let sql = "SELECT error_kind, error_detail FROM llm_run_steps WHERE run_id = ?1
               AND status IN ('failed', 'partial') AND error_kind IS NOT NULL ORDER BY seq LIMIT 1";
        let row = self.conn.query_row(sql, [run], |r| {
            let detail: Option<String> = r.get(1)?;
            Ok(Fault {
                kind: r.get(0)?,
                detail: detail.unwrap_or_default(),
            })
        });
        Ok(row.optional()?)
    }

    /// The runs that a stop of the app interrupted, the oldest first. `most`: a run that was resumed so
    /// often is left alone.
    pub fn resumable_runs(&self, most: i64) -> Result<Vec<Run>, Error> {
        let sql = format!(
            "SELECT {RUN} FROM llm_runs WHERE status = 'interrupted' AND error_kind IS NULL
               AND resume_count < ?1 ORDER BY started_at, id"
        );
        let mut query = self.conn.prepare(&sql)?;
        let rows = query.query_map([most], run)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn has_checkpoint(&self, run: &str) -> Result<bool, Error> {
        let sql = "SELECT 1 FROM llm_checkpoints WHERE thread_id = ?1 LIMIT 1";
        Ok(self.conn.prepare_cached(sql)?.exists([run])?)
    }

    pub fn delete_checkpoints(&mut self, run: &str) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        delete_checkpoints(&tx, run)?;
        tx.commit()?;
        Ok(())
    }

    /// The steps that are still open when their run ends.
    pub fn close_steps(&self, run: &str, status: &str, error: Option<&Fault>) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE llm_run_steps SET status = ?2, error_kind = ?3, error_detail = ?4, finished_at = ?5
             WHERE run_id = ?1 AND status = 'running'",
            params![run, status, error.map(|e| &e.kind), error.map(|e| reason(&e.detail)), now()],
        )?;
        Ok(())
    }

    /// At the start of the app nothing runs. A run with a checkpoint can go on, and one without cannot.
    /// Gives how many of each there were.
    pub fn recover_runs(&mut self) -> Result<(usize, usize), Error> {
        let tx = self.conn.transaction()?;
        let now = now();
        const HAS: &str = "EXISTS (SELECT 1 FROM llm_checkpoints c WHERE c.thread_id = r.id)";
        let open = |has: &str| {
            format!("run_id IN (SELECT r.id FROM llm_runs r WHERE r.status = 'running' AND {has})")
        };
        let none = format!("NOT {HAS}");
        tx.execute(
            &format!(
                "UPDATE llm_run_steps SET status = 'interrupted', finished_at = ?1
                 WHERE status = 'running' AND {}",
                open(HAS)
            ),
            [now],
        )?;
        tx.execute(
            &format!(
                "UPDATE llm_run_steps SET status = 'failed', error_kind = 'interrupted_before_checkpoint',
                   finished_at = ?1 WHERE status = 'running' AND {}",
                open(&none)
            ),
            [now],
        )?;
        let interrupted = tx.execute(
            &format!(
                "UPDATE llm_runs AS r SET status = 'interrupted', updated_at = ?1, finished_at = ?1
                 WHERE r.status = 'running' AND {HAS}"
            ),
            [now],
        )?;
        let failed = tx.execute(
            "UPDATE llm_runs SET status = 'failed', error_kind = 'interrupted_before_checkpoint',
               error_detail = 'The app stopped before the first checkpoint.', updated_at = ?1, finished_at = ?1
             WHERE status = 'running'",
            [now],
        )?;
        tx.commit()?;
        Ok((interrupted, failed))
    }
}
