//! Reads the runs and calls of a meeting for the page that shows them (`llm/record-read.ts`,
//! `meetings/llm-record-read.ts`).

use crate::{Db, Error};
use openstyle_model::{
    LlmAttempt, LlmCall, LlmCallText, LlmCalls, LlmLink, LlmMessage, LlmRun, LlmStep,
};
use rusqlite::{OptionalExtension, Row, params, types::Value as Cell};
use serde_json::{Value, json};
use std::collections::HashSet;

const RUN_STATES: [&str; 6] = [
    "running",
    "succeeded",
    "partial",
    "failed",
    "cancelled",
    "interrupted",
];
const STEP_STATES: [&str; 8] = [
    "pending",
    "running",
    "succeeded",
    "partial",
    "failed",
    "skipped",
    "cancelled",
    "interrupted",
];
const ERRORS: [&str; 25] = [
    "length",
    "content_filter",
    "unexpected_tool_calls",
    "abnormal_stop",
    "reasoning_leak",
    "schema",
    "model_mismatch",
    "cancelled",
    "provider_timeout",
    "provider_rate_limited",
    "provider_unavailable",
    "provider_auth",
    "provider_invalid_request",
    "model_unavailable",
    "model_missing",
    "engine_not_ready",
    "deadline_exceeded",
    "budget_exceeded",
    "empty_input",
    "save_failed",
    "internal",
    "interrupted_before_checkpoint",
    "graph_changed",
    "transcript_changed",
    "folder_changed",
];
const SKIPS: [&str; 12] = [
    "no_labels",
    "all_confirmed",
    "stopped",
    "cancelled",
    "speakers_skipped",
    "speakers_failed",
    "not_saved",
    "meeting_gone",
    "empty_transcript",
    "auto_title_off",
    "title_kept",
    "no_summary",
];
/// The steps that ask a model.
const ASKS: &str =
    "('correctChunk', 'identifySpeakers', 'summarize', 'suggestTags', 'suggestTitle')";

fn known(text: String, all: &[&str]) -> String {
    match all.contains(&&*text) {
        true => text,
        false => "unknown".into(),
    }
}

fn error_kind(kind: Option<String>) -> Option<String> {
    kind.map(|k| known(k, &ERRORS))
}

/// The text of good JSON.
fn good(text: Option<String>) -> Option<String> {
    let value: Value = serde_json::from_str(&text?).ok()?;
    (!value.is_null()).then(|| value.to_string())
}

fn step(r: &Row) -> rusqlite::Result<LlmStep> {
    let (kind, error): (Option<String>, Option<String>) = (r.get(4)?, r.get(5)?);
    let skipped = kind.as_deref() == Some("skipped");
    Ok(LlmStep {
        key: r.get(0)?,
        node: r.get(1)?,
        state: known(r.get(2)?, &STEP_STATES),
        attempts: r.get(3)?,
        skipped: error.clone().filter(|e| skipped && SKIPS.contains(&&**e)),
        error_kind: error_kind(kind.filter(|_| !skipped)),
        error: error.filter(|_| !skipped),
        started_at: r.get(6)?,
        finished_at: r.get(7)?,
        calls: r.get(8)?,
    })
}

fn retrieval(of: &Value) -> Option<String> {
    let (model, meetings, chunks) = (
        of["modelId"].as_str()?,
        of["meetingIds"].as_array()?,
        of["chunkIds"].as_array()?,
    );
    let meetings: Vec<&str> = meetings.iter().filter_map(Value::as_str).collect();
    let chunks: Vec<i64> = chunks.iter().filter_map(Value::as_i64).collect();
    let all = json!({ "modelId": model, "meetingIds": meetings, "chunkIds": chunks });
    Some(all.to_string())
}

fn run(r: &Row) -> rusqlite::Result<LlmRun> {
    let result: Option<String> = r.get(8)?;
    let result: Value = result
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    Ok(LlmRun {
        id: r.get(0)?,
        kind: r.get(1)?,
        by_button: r.get::<_, String>(2)? == "button",
        state: known(r.get(3)?, &RUN_STATES),
        resumes: r.get(4)?,
        started_at: r.get(5)?,
        finished_at: r.get(6)?,
        lost: r.get(7)?,
        corrected: result["correctedCount"].as_i64(),
        dropped: result["droppedCount"].as_i64(),
        suggested: result["suggestionCount"].as_i64(),
        retrieval: retrieval(&result["retrieval"]),
        error_kind: error_kind(r.get(9)?),
        error: r.get(10)?,
        calls: r.get(11)?,
        failed_calls: r.get(12)?,
        input_tokens: r.get(13)?,
        output_tokens: r.get(14)?,
        reasoning_tokens: r.get(15)?,
        model_steps: r.get(16)?,
        failed_steps: r.get(17)?,
        steps: vec![],
    })
}

fn call(r: &Row) -> rusqlite::Result<LlmCall> {
    Ok(LlmCall {
        id: r.get(0)?,
        run: r.get(1)?,
        step: r.get(2)?,
        node: r.get(3)?,
        attempt: r.get(4)?,
        again: r.get(5)?,
        provider: r.get(6)?,
        requested: r.get(7)?,
        served: r.get(8)?,
        finish: r.get(9)?,
        finish_raw: r.get(10)?,
        input_tokens: r.get(11)?,
        output_tokens: r.get(12)?,
        reasoning_tokens: r.get(13)?,
        cached_tokens: r.get(14)?,
        queued_ms: r.get(15)?,
        latency_ms: r.get(16)?,
        error_kind: error_kind(r.get(17)?),
        error: r.get(18)?,
        started_at: r.get(19)?,
        finished_at: r.get(20)?,
        links: vec![],
        text: None,
    })
}

const CALL: &str = "id, run_id, step_key, node, attempt, retry_reason, provider, requested_model, served_model,
    finish_unified, finish_raw, input_tokens, output_tokens, reasoning_tokens, cached_tokens, queued_ms,
    latency_ms, error_kind, error_detail, started_at, finished_at";

impl Db {
    /// The newest first, with only their open and bad steps.
    pub fn llm_runs(&self, meeting: &str, most: u32) -> Result<Vec<LlmRun>, Error> {
        let order = "ORDER BY r.started_at DESC, r.rowid DESC LIMIT ?2";
        let some = " AND s.status IN ('failed', 'partial', 'interrupted', 'running')";
        self.runs_where(order, params![meeting, most], some)
    }

    /// With all its steps.
    pub fn llm_run(&self, meeting: &str, id: &str) -> Result<Option<LlmRun>, Error> {
        Ok(self
            .runs_where("AND r.id = ?2", params![meeting, id], "")?
            .pop())
    }

    fn runs_where(
        &self,
        which: &str,
        with: impl rusqlite::Params,
        steps: &str,
    ) -> Result<Vec<LlmRun>, Error> {
        let sum = |of: &str| {
            format!("(SELECT COALESCE(sum({of}), 0) FROM llm_calls c WHERE c.run_id = r.id)")
        };
        let asks = format!(
            "SELECT count(*) FROM llm_run_steps s WHERE s.run_id = r.id AND s.node IN {ASKS}"
        );
        let sql = format!(
            "SELECT r.id, r.kind, r.started_by, r.status, r.resume_count, r.started_at, r.finished_at, r.lost_records,
               r.result_json, r.error_kind, r.error_detail, {}, {}, {}, {}, {}, ({asks}),
               ({asks} AND s.status IN ('failed', 'partial'))
             FROM llm_runs r WHERE r.scope = 'meeting' AND r.scope_id = ?1 {which}",
            sum("1"),
            sum("c.error_kind IS NOT NULL"),
            sum("input_tokens"),
            sum("output_tokens"),
            sum("reasoning_tokens"),
        );
        let mut query = self.conn.prepare_cached(&sql)?;
        let mut all: Vec<LlmRun> = query.query_map(with, run)?.collect::<Result<_, _>>()?;
        let mut query = self.conn.prepare_cached(&format!(
            "SELECT s.step_key, s.node, s.status, s.attempts, s.error_kind, s.error_detail, s.started_at, s.finished_at,
               (SELECT count(*) FROM llm_calls c WHERE c.run_id = s.run_id AND (c.step_key = s.step_key
                  OR substr(c.step_key, 1, length(s.step_key) + 1) = s.step_key || '/'))
             FROM llm_run_steps s WHERE s.run_id = ?1{steps} ORDER BY s.seq"
        ))?;
        for run in &mut all {
            run.steps = query
                .query_map([&run.id], step)?
                .collect::<Result<_, _>>()?;
        }
        Ok(all)
    }

    /// `whole`: also the questions and the answers. `now`: the fingerprints of the transcript as it is, so that
    /// a name from older voices is marked.
    pub fn llm_calls(
        &self,
        meeting: &str,
        which: &LlmCalls,
        whole: bool,
        most: u32,
        now: &[String],
    ) -> Result<Vec<LlmCall>, Error> {
        let text = |t: &str| Cell::Text(t.into());
        let old = "ORDER BY started_at, id";
        let new = "ORDER BY started_at DESC, id DESC";
        let none = || (Cell::Null, Cell::Null);
        let run = "AND run_id = ?2";
        let (filter, (a, b), order) = match which {
            LlmCalls::All => ("", none(), new),
            LlmCalls::Failed => ("AND error_kind IS NOT NULL", none(), new),
            LlmCalls::One { id } => ("AND id = ?2", (Cell::Integer(*id), Cell::Null), old),
            LlmCalls::Run { run: id } => (run, (text(id), Cell::Null), old),
            LlmCalls::Step { run, key } => (
                "AND run_id = ?2 AND (step_key = ?3 OR substr(step_key, 1, length(?3) + 1) = ?3 || '/')",
                (text(run), text(key)),
                old,
            ),
            LlmCalls::Segment { id } => match self.call_of_segment(meeting, id)? {
                Some(id) => ("AND id = ?2", (Cell::Integer(id), Cell::Null), old),
                None => return Ok(vec![]),
            },
            LlmCalls::Speaker { label } => match self.run_of_speaker(meeting, label)? {
                Some(run) => (
                    "AND run_id = ?2 AND id IN (SELECT call_id FROM llm_call_links WHERE target_type = 'speaker' AND target_id = ?3)",
                    (text(&run), text(label)),
                    old,
                ),
                None => return Ok(vec![]),
            },
            LlmCalls::Summary => match self.run_of_summary(meeting)? {
                Some(id) => (
                    "AND run_id = ?2 AND node = 'summarize'",
                    (text(&id), Cell::Null),
                    old,
                ),
                None => return Ok(vec![]),
            },
        };
        let sql = format!(
            "SELECT {CALL} FROM llm_calls WHERE scope = 'meeting' AND scope_id = ?1 AND (?2 IS NULL OR 1) AND (?3 IS NULL OR 1)
               {filter} {order} LIMIT ?4"
        );
        let mut query = self.conn.prepare_cached(&sql)?;
        let rows = query.query_map(params![meeting, a, b, most], call)?;
        let mut all: Vec<LlmCall> = rows.collect::<Result<_, _>>()?;
        let only = match which {
            LlmCalls::Segment { id } => Some(("segment", id)),
            LlmCalls::Speaker { label } => Some(("speaker", label)),
            _ => None,
        };
        let now: HashSet<&str> = now.iter().map(|n| &**n).collect();
        for call in &mut all {
            call.links = self.links(call, &now)?;
            if let Some((target, id)) = only {
                call.links
                    .retain(|l| l.target == target && l.target_id == *id);
            }
            if whole {
                call.text = Some(self.text_of(call)?);
            }
        }
        Ok(all)
    }

    fn links(&self, of: &LlmCall, now: &HashSet<&str>) -> Result<Vec<LlmLink>, Error> {
        let sql = "SELECT input_hash FROM llm_runs WHERE id = ?1";
        let hash: Option<String> = self
            .conn
            .prepare_cached(sql)?
            .query_row([&of.run], |r| r.get(0))?;
        let stale = hash.is_none_or(|h| !now.contains(&*h));
        let mut query = self.conn.prepare_cached(
            "SELECT id, target_type, target_id, outcome, reason, applied_text, verdict_json FROM llm_call_links
             WHERE call_id = ?1 ORDER BY id",
        )?;
        let rows = query.query_map([of.id], |r| {
            let (target, outcome): (String, String) = (r.get(1)?, r.get(3)?);
            Ok(LlmLink {
                id: r.get(0)?,
                stale: stale && target == "speaker",
                target,
                target_id: r.get(2)?,
                applied: match &*outcome {
                    "applied" => Some(true),
                    "dropped" => Some(false),
                    _ => None,
                },
                reason: r.get(4)?,
                text: r.get(5)?,
                verdict: good(r.get(6)?),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn text_of(&self, of: &LlmCall) -> Result<LlmCallText, Error> {
        let mut query = self.conn.prepare_cached(
            "SELECT id, attempt, finish_unified, error_kind, latency_ms FROM llm_calls
             WHERE run_id = ?1 AND step_key = ?2 ORDER BY attempt, id",
        )?;
        let rows = query.query_map([&of.run, &of.step], |r| {
            Ok(LlmAttempt {
                id: r.get(0)?,
                attempt: r.get(1)?,
                finish: r.get(2)?,
                error_kind: error_kind(r.get(3)?),
                latency_ms: r.get(4)?,
            })
        })?;
        let attempts = rows.collect::<Result<_, _>>()?;
        let mut query = self.conn.prepare_cached(
            "SELECT messages_json, schema_name, schema_version, schema_json, params_json, raw_text, parsed_json,
               reasoning_chars FROM llm_calls WHERE id = ?1",
        )?;
        let text = query.query_row([of.id], |r| {
            let messages: Value = serde_json::from_str(&r.get::<_, String>(0)?).unwrap_or_default();
            let messages = messages
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| LlmMessage {
                    role: m["role"].as_str().unwrap_or_default().into(),
                    content: match &m["content"] {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    },
                });
            Ok(LlmCallText {
                messages: messages.collect(),
                schema_name: r.get(1)?,
                schema_version: r.get(2)?,
                schema: good(r.get(3)?),
                params: good(r.get(4)?),
                raw: r.get(5)?,
                parsed: good(r.get(6)?),
                reasoning_chars: r.get(7)?,
                attempts,
            })
        });
        Ok(text?)
    }

    fn call_of_segment(&self, meeting: &str, id: &str) -> Result<Option<i64>, Error> {
        let sql = "SELECT l.call_id FROM llm_call_links l
               JOIN meeting_segments s ON s.id = l.target_id AND s.meeting_id = l.scope_id
             WHERE l.scope = 'meeting' AND l.scope_id = ?1 AND l.target_type = 'segment' AND l.target_id = ?2
               AND l.outcome = 'applied' AND l.applied_text = s.enhanced_text
             ORDER BY l.created_at DESC, l.id DESC LIMIT 1";
        let mut query = self.conn.prepare_cached(sql)?;
        Ok(query.query_row([meeting, id], |r| r.get(0)).optional()?)
    }

    fn run_of_speaker(&self, meeting: &str, label: &str) -> Result<Option<String>, Error> {
        let of = "SELECT c.run_id FROM llm_call_links l JOIN llm_calls c ON c.id = l.call_id";
        let own = "WHERE l.scope = 'meeting' AND l.scope_id = ?1 AND l.target_type = 'speaker' AND l.target_id = ?2";
        let made = format!(
            "{of} JOIN meeting_speakers s ON s.meeting_id = l.scope_id AND s.speaker_label = l.target_id {own}
               AND l.outcome = 'applied' AND l.applied_text = s.suggested_name ORDER BY l.created_at DESC, l.id DESC LIMIT 1"
        );
        let newest = format!("{of} {own} ORDER BY c.started_at DESC, l.id DESC LIMIT 1");
        for sql in [made, newest] {
            let mut query = self.conn.prepare_cached(&sql)?;
            if let Some(run) = query.query_row([meeting, label], |r| r.get(0)).optional()? {
                return Ok(Some(run));
            }
        }
        Ok(None)
    }

    fn run_of_summary(&self, meeting: &str) -> Result<Option<String>, Error> {
        let sql = "SELECT c.run_id FROM llm_call_links l JOIN llm_calls c ON c.id = l.call_id
               JOIN meeting_summaries s ON s.meeting_id = l.scope_id
             WHERE l.scope = 'meeting' AND l.scope_id = ?1 AND l.target_type = 'summary' AND l.outcome = 'applied'
               AND l.applied_text = CAST(s.created_at AS TEXT) ORDER BY l.created_at DESC, l.id DESC LIMIT 1";
        let mut query = self.conn.prepare_cached(sql)?;
        Ok(query.query_row([meeting], |r| r.get(0)).optional()?)
    }
}
