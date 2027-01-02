//! What Enhance and Summarize read and write (`nodes/{prepare,save,suggest-tags}.ts`, `input-hash.ts`,
//! `summary-store.ts`, `tags.ts`, `meeting-title.ts`), and the save point of a run.

use crate::{Db, Error, runs::Link};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;
use std::collections::HashMap;

/// A name and its description.
pub type Folder = (String, Option<String>);

/// What a run knows about a meeting besides its words.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub title: Option<String>,
    pub title_source: Option<String>,
    /// What the person wrote about it.
    pub context: Option<String>,
    pub language: Option<String>,
    /// JSON
    pub attendees: Option<String>,
    pub audio_dir: Option<String>,
    pub status: String,
    pub folder_id: Option<String>,
    pub folder: Option<Folder>,
    pub parent: Option<Folder>,
    /// Names that the person confirmed in other meetings of this folder, the most frequent first.
    pub regulars: Vec<String>,
}

/// One text as the fingerprint of the input reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub id: String,
    pub text: String,
    /// The voice after all merges. `None`: the person at this Mac, or nobody knows.
    pub label: Option<String>,
    pub enhanced: Option<String>,
    pub name: Option<String>,
}

/// A name that the app suggests. The person confirms it.
#[derive(Clone, Debug)]
pub struct Suggestion {
    pub label: String,
    pub name: String,
    pub evidence: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub markdown: String,
    pub json: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    /// `None`: no model of the app wrote it.
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cost: Option<f64>,
    /// A part of it comes from an answer that the limit cut.
    pub partial: bool,
    pub created_at: i64,
}

/// The save point of a run.
#[derive(Clone, Debug, PartialEq)]
pub enum Checkpoint {
    None,
    Own(Value),
    /// Of the Electron app, or of another version. Nobody here can read it, so the run starts again.
    Foreign,
}

/// LangGraph has an empty name here, so nobody takes one for the other.
const SPACE: &str = "openstyle-native";

impl Db {
    pub fn enhance_facts(&self, id: &str) -> Result<Option<Facts>, Error> {
        let sql = "SELECT m.title, m.title_source, m.context, m.language, m.calendar_attendees, m.audio_dir,
               m.status, m.folder_id, f.name, f.description, p.name, p.description
             FROM meetings m LEFT JOIN meeting_folders f ON f.id = m.folder_id
               LEFT JOIN meeting_folders p ON p.id = f.parent_id WHERE m.id = ?1";
        let row = self.conn.query_row(sql, [id], |r| {
            let folder = |at| {
                let name: Option<String> = r.get(at)?;
                let text = r.get(at + 1)?;
                Ok::<_, rusqlite::Error>(name.map(|name| (name, text)))
            };
            Ok(Facts {
                title: r.get(0)?,
                title_source: r.get(1)?,
                context: r.get(2)?,
                language: r.get(3)?,
                attendees: r.get(4)?,
                audio_dir: r.get(5)?,
                status: r.get(6)?,
                folder_id: r.get(7)?,
                folder: folder(8)?,
                parent: folder(10)?,
                regulars: vec![],
            })
        });
        let Some(mut facts) = row.optional()? else {
            return Ok(None);
        };
        if let Some(folder) = &facts.folder_id {
            let mut query = self.conn.prepare(
                "SELECT s.display_name, COUNT(*) AS freq FROM meeting_speakers s
                   JOIN meetings m ON m.id = s.meeting_id
                 WHERE m.folder_id = ?1 AND m.id != ?2 AND s.display_name IS NOT NULL
                   AND trim(s.display_name) != '' AND s.confirmed_at IS NOT NULL
                 GROUP BY lower(trim(s.display_name)) ORDER BY freq DESC LIMIT 15",
            )?;
            let names = query.query_map([folder, id], |r| r.get(0))?;
            facts.regulars = names.collect::<Result<_, _>>()?;
        }
        Ok(Some(facts))
    }

    /// All texts of a meeting as a run reads them.
    pub fn enhance_input(&self, meeting: &str) -> Result<Vec<Input>, Error> {
        let voices = self.speaker_rows(meeting)?;
        let voices: HashMap<&str, _> = voices.iter().map(|v| (&*v.label, v)).collect();
        let filled = |text: Option<String>| text.filter(|t| !t.is_empty());
        let space = |c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}'; // as in JavaScript
        let all = self.segments(meeting)?.into_iter();
        let all = all.filter(|s| s.status == "ok" && !s.id.is_empty());
        let all = all.filter_map(|s| {
            let text = s.text.filter(|t| !t.trim_matches(space).is_empty())?;
            let label = filled(s.label).filter(|_| s.source == "system");
            let end = |l: String| {
                let to = voices.get(&*l).and_then(|v| v.merged_into.clone());
                to.unwrap_or(l)
            };
            let label = label.map(end);
            let voice = label.as_deref().and_then(|l| voices.get(l));
            Some(Input {
                id: s.id,
                text,
                name: voice.and_then(|v| filled(v.name.clone())),
                label,
                enhanced: filled(s.enhanced),
            })
        });
        Ok(all.collect())
    }

    pub fn has_meeting(&self, id: &str) -> Result<bool, Error> {
        let sql = "SELECT 1 FROM meetings WHERE id = ?1";
        Ok(self.conn.prepare_cached(sql)?.exists([id])?)
    }

    /// The corrected texts of one answer. `None` takes an older correction away.
    pub fn save_corrections(
        &mut self,
        texts: &[(String, Option<String>)],
        links: &[(i64, Link)],
    ) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        for (id, text) in texts {
            let sql = "UPDATE meeting_segments SET enhanced_text = ?2 WHERE id = ?1";
            tx.prepare_cached(sql)?.execute(params![id, text])?;
        }
        for (call, link) in links {
            Self::link_call(&tx, *call, link)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A name that the person gave stays. The suggestion is next to it.
    pub fn save_suggestions(
        &mut self,
        meeting: &str,
        all: &[Suggestion],
        links: &[(i64, Link)],
        at: i64,
    ) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        for s in all {
            tx.execute(
                "INSERT INTO meeting_speakers (meeting_id, speaker_label, suggested_name, suggested_evidence,
                   suggested_kind, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(meeting_id, speaker_label) DO UPDATE SET suggested_name = excluded.suggested_name,
                   suggested_evidence = excluded.suggested_evidence, suggested_kind = excluded.suggested_kind,
                   updated_at = excluded.updated_at",
                params![meeting, s.label, s.name, s.evidence, s.kind, at],
            )?;
        }
        for (call, link) in links {
            Self::link_call(&tx, *call, link)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The older summary stays as a version. `run`: when the app stopped after this write and before the next
    /// save point, the run comes here again, and then the same summary changes nothing.
    pub fn save_summary(
        &mut self,
        meeting: &str,
        run: Option<&str>,
        s: &Summary,
        links: &[(i64, Link)],
    ) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        let sql =
            "SELECT 1 FROM meeting_summaries s JOIN llm_runs r ON r.id = ?2 WHERE s.meeting_id = ?1
               AND s.created_at >= r.started_at AND s.markdown = ?3 AND s.summary_json = ?4";
        if tx
            .prepare(sql)?
            .exists(params![meeting, run, s.markdown, s.json])?
        {
            return Ok(());
        }
        tx.execute(
            "INSERT INTO meeting_summary_versions (meeting_id, markdown, summary_json, llm_provider, llm_model,
               input_tokens, output_tokens, cost_usd, created_at, partial, replaced_at)
             SELECT meeting_id, markdown, summary_json, llm_provider, llm_model, input_tokens, output_tokens,
               cost_usd, created_at, partial, ?2 FROM meeting_summaries WHERE meeting_id = ?1",
            params![meeting, s.created_at],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO meeting_summaries (meeting_id, markdown, summary_json, llm_provider,
               llm_model, input_tokens, output_tokens, cost_usd, created_at, partial)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                meeting,
                s.markdown,
                s.json,
                s.provider,
                s.model,
                s.input_tokens,
                s.output_tokens,
                s.cost,
                s.created_at,
                s.partial,
            ],
        )?;
        let sql = "UPDATE meetings SET status = 'summarized' WHERE id = ?1";
        tx.execute(sql, [meeting])?;
        for (call, link) in links {
            Self::link_call(&tx, *call, link)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The names of all tags, the most used first.
    pub fn tags_by_use(&self, most: usize) -> Result<Vec<String>, Error> {
        let mut query = self.conn.prepare(
            "SELECT t.name FROM tags t LEFT JOIN meeting_tags mt ON mt.tag_id = t.id
             GROUP BY t.id ORDER BY COUNT(mt.meeting_id) DESC, t.name LIMIT ?1",
        )?;
        let names = query.query_map([most as i64], |r| r.get(0))?;
        Ok(names.collect::<Result<_, _>>()?)
    }

    pub fn meeting_tags(&self, meeting: &str) -> Result<Vec<String>, Error> {
        let mut query = self.conn.prepare_cached(
            "SELECT t.name FROM meeting_tags mt JOIN tags t ON t.id = mt.tag_id
             WHERE mt.meeting_id = ?1 ORDER BY t.name",
        )?;
        let names = query.query_map([meeting], |r| r.get(0))?;
        Ok(names.collect::<Result<_, _>>()?)
    }

    /// Adds tags, and never takes one away. Gives the new ones.
    pub fn suggest_tags(
        &mut self,
        meeting: &str,
        names: &[String],
        at: i64,
    ) -> Result<Vec<String>, Error> {
        const MOST: usize = 20;
        if !self.has_meeting(meeting)? {
            return Ok(vec![]);
        }
        let now = self.meeting_tags(meeting)?;
        let room = MOST.saturating_sub(now.len());
        let new = names.iter().filter(|n| !now.contains(n)).take(room);
        let new: Vec<String> = new.cloned().collect();
        let tx = self.conn.transaction()?;
        for name in &new {
            tx.execute(
                "INSERT INTO tags (id, name, created_at) VALUES (lower(hex(randomblob(16))), ?1, ?2)
                 ON CONFLICT(name) DO NOTHING",
                params![name, at],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO meeting_tags (meeting_id, tag_id, source, created_at)
                 SELECT ?1, id, 'llm', ?3 FROM tags WHERE name = ?2",
                params![meeting, name, at],
            )?;
        }
        tx.commit()?;
        Ok(new)
    }

    /// The stored summary of a meeting: its JSON and its text.
    pub fn summary_texts(&self, meeting: &str) -> Result<(Option<String>, Option<String>), Error> {
        let sql = "SELECT summary_json, markdown FROM meeting_summaries WHERE meeting_id = ?1";
        let row = self
            .conn
            .query_row(sql, [meeting], |r| Ok((r.get(0)?, r.get(1)?)));
        Ok(row.optional()?.unwrap_or_default())
    }

    /// Only over a title that no person and no calendar gave. False: the person was faster.
    pub fn suggest_title(&self, meeting: &str, title: &str) -> Result<bool, Error> {
        let count = self.conn.execute(
            "UPDATE meetings SET title = ?2, title_source = 'ai'
             WHERE id = ?1 AND title_source IN ('default', 'file')",
            [meeting, title],
        )?;
        Ok(count > 0)
    }

    pub fn set_enhanced(&self, meeting: &str, at: i64) -> Result<(), Error> {
        let sql = "UPDATE meetings SET enhanced_at = ?2 WHERE id = ?1";
        self.conn.execute(sql, params![meeting, at])?;
        Ok(())
    }

    /// Replaces the save point of a run. `format`: a later version that writes something else has another
    /// number, and then nobody reads the old one.
    pub fn save_checkpoint(&self, run: &str, format: u32, state: &Value) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR REPLACE INTO llm_checkpoints (thread_id, checkpoint_ns, checkpoint_id, type, checkpoint)
             VALUES (?1, ?2, 'state', ?3, ?4)",
            params![run, SPACE, format!("{SPACE}/{format}"), state.to_string().into_bytes()],
        )?;
        Ok(())
    }

    pub fn checkpoint(&self, run: &str, format: u32) -> Result<Checkpoint, Error> {
        let sql = "SELECT type, checkpoint FROM llm_checkpoints
             WHERE thread_id = ?1 AND checkpoint_ns = ?2 AND checkpoint_id = 'state'";
        let row = self.conn.query_row(sql, [run, SPACE], |r| {
            // Anything else than a text and bytes is not from here.
            let kind = r.get_ref(0)?.as_str().ok().map(str::to_owned);
            let bytes = r.get_ref(1)?.as_blob().ok().map(<[u8]>::to_vec);
            Ok((kind, bytes))
        });
        let Some((kind, bytes)) = row.optional()? else {
            return Ok(match self.has_checkpoint(run)? {
                true => Checkpoint::Foreign,
                false => Checkpoint::None,
            });
        };
        let own = kind.as_deref() == Some(&format!("{SPACE}/{format}"));
        let state = bytes
            .filter(|_| own)
            .and_then(|b| serde_json::from_slice(&b).ok());
        Ok(state.map_or(Checkpoint::Foreign, Checkpoint::Own))
    }
}
