//! The rows of a transcript: the texts, the voices and their names. The SQL is that of the routes of the
//! Electron app.

use crate::{Db, Error};
use rusqlite::{OptionalExtension, Row, params};

/// One row of `meeting_segments`.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub id: String,
    /// `mic` or `system`
    pub source: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: Option<String>,
    /// `ok`, `failed`, `empty` or `filtered`
    pub status: String,
    pub label: Option<String>,
    pub enhanced: Option<String>,
}

/// The voice of a text. `None`: nobody knows it.
pub struct Label {
    pub id: String,
    pub label: Option<String>,
}

/// A text that several voices said, with a part for each.
pub struct Split {
    /// The row that the parts replace.
    pub id: String,
    pub parts: Vec<Part>,
}

pub struct Part {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub label: Option<String>,
}

/// One row of `meeting_speakers`, as a new run keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeakerRow {
    pub label: String,
    pub name: Option<String>,
    pub suggested_name: Option<String>,
    pub suggested_evidence: Option<String>,
    pub suggested_kind: Option<String>,
    pub merged_into: Option<String>,
    pub confirmed_at: Option<i64>,
    pub updated_at: i64,
}

/// One voice of a meeting for the person.
#[derive(Clone, Debug, PartialEq)]
pub struct Speaker {
    pub label: String,
    /// How many texts it has.
    pub texts: i64,
    /// The start of its longest text.
    pub quote: Option<String>,
    pub name: Option<String>,
    pub merged_into: Option<String>,
    /// A model thinks that it is this person. Nobody confirmed it.
    pub suggested: Option<String>,
}

fn speaker_row(r: &Row) -> rusqlite::Result<SpeakerRow> {
    Ok(SpeakerRow {
        label: r.get(0)?,
        name: r.get(1)?,
        suggested_name: r.get(2)?,
        suggested_evidence: r.get(3)?,
        suggested_kind: r.get(4)?,
        merged_into: r.get(5)?,
        confirmed_at: r.get(6)?,
        updated_at: r.get(7)?,
    })
}

/// A sorted JSON list, or `None` when it is empty.
fn list(mut names: Vec<String>) -> Option<String> {
    names.sort();
    names.dedup();
    let quoted = names
        .iter()
        .map(|n| serde_json::to_string(n).expect("a text"));
    let all = quoted.collect::<Vec<_>>().join(",");
    (!names.is_empty()).then(|| format!("[{all}]"))
}

impl Db {
    /// Removes the old transcript, and gives its voices back. Until `keep_speakers`, all names that the
    /// person gave count as lost, so also after a crash the person sees which ones. `None`: no such meeting.
    pub fn begin_transcript(&mut self, id: &str) -> Result<Option<Vec<SpeakerRow>>, Error> {
        let rows = self.speaker_rows(id)?;
        let names = rows
            .iter()
            .filter_map(|r| r.name.clone())
            .filter(|n| !n.is_empty());
        let lost = list(names.collect());
        let tx = self.conn.transaction()?;
        let found = tx.execute(
            "UPDATE meetings SET status = 'transcribing', error = NULL, enhanced_at = NULL,
               transcript_source = NULL, speaker_names_lost = ?2 WHERE id = ?1",
            params![id, lost],
        )?;
        if found != 1 {
            return Ok(None);
        }
        for table in [
            "meeting_segments",
            "meeting_speakers",
            "meeting_diarizer_turns",
        ] {
            tx.execute(&format!("DELETE FROM {table} WHERE meeting_id = ?1"), [id])?;
        }
        tx.commit()?;
        Ok(Some(rows))
    }

    pub fn speaker_rows(&self, id: &str) -> Result<Vec<SpeakerRow>, Error> {
        let mut query = self.conn.prepare_cached(
            "SELECT speaker_label, display_name, suggested_name, suggested_evidence, suggested_kind,
               merged_into, confirmed_at, updated_at
             FROM meeting_speakers WHERE meeting_id = ?1",
        )?;
        let rows = query.query_map([id], speaker_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The voices of the new run get the old names, and the page shows the names that have no place. `seen`: the rows
    /// that were there before the texts got their new labels. What the person confirmed after that is about a new
    /// label, and it stays.
    pub fn keep_speakers(
        &mut self,
        id: &str,
        rows: &[SpeakerRow],
        mut lost: Vec<String>,
        seen: &[SpeakerRow],
    ) -> Result<(), Error> {
        let now = self.speaker_rows(id)?;
        let fresh = |r: &&SpeakerRow| {
            let old = |s: &SpeakerRow| s.label == r.label && s.confirmed_at == r.confirmed_at;
            r.confirmed_at.is_some() && !seen.iter().any(old)
        };
        let fresh: Vec<&SpeakerRow> = now.iter().filter(fresh).collect();
        lost.retain(|name| !fresh.iter().any(|r| r.name.as_ref() == Some(name)));
        let tx = self.conn.transaction()?;
        let labels: Vec<&str> = fresh.iter().map(|r| &*r.label).collect();
        let labels = serde_json::to_string(&labels).unwrap_or_default();
        tx.execute(
            "DELETE FROM meeting_speakers WHERE meeting_id = ?1 AND speaker_label NOT IN (SELECT value FROM json_each(?2))",
            [id, &labels],
        )?;
        for r in rows
            .iter()
            .filter(|r| !fresh.iter().any(|f| f.label == r.label))
        {
            tx.execute(
                "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, suggested_name,
                   suggested_evidence, suggested_kind, merged_into, updated_at, confirmed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![id, r.label, r.name, r.suggested_name, r.suggested_evidence, r.suggested_kind, r.merged_into, r.updated_at, r.confirmed_at],
            )?;
        }
        let sql = "UPDATE meetings SET speaker_names_lost = ?2 WHERE id = ?1";
        tx.execute(sql, params![id, list(lost)])?;
        tx.commit()?;
        Ok(())
    }

    /// The model that hears this meeting.
    pub fn set_meeting_model(&self, id: &str, provider: &str, model: &str) -> Result<(), Error> {
        let sql = "UPDATE meetings SET stt_provider = ?2, stt_model = ?3 WHERE id = ?1";
        self.conn.execute(sql, [id, provider, model])?;
        Ok(())
    }

    /// The model of the last run, when the person still has it.
    pub fn meeting_model(&self, id: &str) -> Result<Option<(String, String)>, Error> {
        let sql = "SELECT stt_provider, stt_model FROM meetings m WHERE id = ?1 AND EXISTS (
            SELECT 1 FROM model_configs WHERE provider = m.stt_provider AND model_id = m.stt_model)";
        let row = self
            .conn
            .query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?)));
        Ok(row.optional()?)
    }

    pub fn meeting_language(&self, id: &str) -> Result<Option<String>, Error> {
        let sql = "SELECT language FROM meetings WHERE id = ?1";
        let row = self.conn.query_row(sql, [id], |r| r.get(0)).optional()?;
        Ok(row.flatten())
    }

    /// `None`: the next run finds it.
    pub fn set_meeting_language(&self, id: &str, language: Option<&str>) -> Result<(), Error> {
        let sql = "UPDATE meetings SET language = ?2 WHERE id = ?1";
        self.conn.execute(sql, params![id, language])?;
        Ok(())
    }

    /// The guests of the event, and what the person wrote about the meeting: names for the speech model.
    pub fn meeting_words(&self, id: &str) -> Result<(Option<String>, Option<String>), Error> {
        let sql = "SELECT calendar_attendees, context FROM meetings WHERE id = ?1";
        let row = self
            .conn
            .query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?)));
        Ok(row.optional()?.unwrap_or_default())
    }

    pub fn add_segment(&self, meeting: &str, index: usize, s: &Segment) -> Result<(), Error> {
        self.conn.prepare_cached(
            "INSERT OR REPLACE INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?
        .execute(params![s.id, meeting, s.source, index as i64, s.start_ms, s.end_ms, s.text, s.status])?;
        Ok(())
    }

    /// The new text of a piece that had failed. Its id can be that of another position in the new run, so
    /// its time names it.
    pub fn retry_segment(&self, meeting: &str, s: &Segment) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE meeting_segments SET text = ?5, status = ?6
             WHERE meeting_id = ?1 AND source = ?2 AND start_ms = ?3 AND end_ms = ?4",
            params![meeting, s.source, s.start_ms, s.end_ms, s.text, s.status],
        )?;
        Ok(())
    }

    pub fn segments(&self, meeting: &str) -> Result<Vec<Segment>, Error> {
        let mut query = self.conn.prepare_cached(
            "SELECT id, source, COALESCE(start_ms, 0), COALESCE(end_ms, start_ms, 0), text, status, speaker_label,
               enhanced_text
             FROM meeting_segments WHERE meeting_id = ?1 ORDER BY idx, start_ms, id",
        )?;
        let rows = query.query_map([meeting], |r| {
            Ok(Segment {
                id: r.get(0)?,
                source: r.get(1)?,
                start_ms: r.get(2)?,
                end_ms: r.get(3)?,
                text: r.get(4)?,
                status: r.get::<_, Option<_>>(5)?.unwrap_or_default(),
                label: r.get(6)?,
                enhanced: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The voices of all texts of the Mac, the texts that have several, and the turns that they come from:
    /// who, start and end.
    /// `forget`: the old names go away in the same step, because they belong to the old numbers.
    pub fn label_segments(
        &mut self,
        meeting: &str,
        labels: &[Label],
        splits: &[Split],
        turns: &[(String, i64, i64)],
        forget: bool,
    ) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        if forget {
            let sql = "DELETE FROM meeting_speakers WHERE meeting_id = ?1";
            tx.execute(sql, [meeting])?;
        }
        for l in labels {
            let sql = "UPDATE meeting_segments SET speaker_label = ?2 WHERE id = ?1";
            tx.prepare_cached(sql)?.execute(params![l.id, l.label])?;
        }
        for split in splits {
            let sql = "SELECT idx FROM meeting_segments WHERE id = ?1";
            let index: i64 = tx.query_row(sql, [&split.id], |r| r.get(0))?;
            tx.execute("DELETE FROM meeting_segments WHERE id = ?1", [&split.id])?;
            for (n, part) in split.parts.iter().enumerate() {
                tx.execute(
                    "INSERT OR REPLACE INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text,
                       status, speaker_label)
                     VALUES (?1, ?2, 'system', ?3, ?4, ?5, ?6, 'ok', ?7)",
                    params![format!("{}:{n}", split.id), meeting, index, part.start_ms, part.end_ms, part.text, part.label],
                )?;
            }
        }
        tx.execute(
            "DELETE FROM meeting_diarizer_turns WHERE meeting_id = ?1",
            [meeting],
        )?;
        for (i, (who, start, end)) in turns.iter().enumerate() {
            tx.prepare_cached(
                "INSERT INTO meeting_diarizer_turns (meeting_id, idx, speaker_id, start_ms, end_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![meeting, i as i64, who, start, end])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The end of a run. `done`: the transcript is complete, perhaps with an error about some pieces.
    pub fn end_transcript(&self, id: &str, done: bool, error: Option<&str>) -> Result<(), Error> {
        let status = if done { "transcribed" } else { "failed" };
        let sql = "UPDATE meetings SET status = ?2, error = ?3 WHERE id = ?1";
        self.conn.execute(sql, params![id, status, error])?;
        Ok(())
    }

    /// After new tries: the state of the meeting stays.
    pub fn set_meeting_error(&self, id: &str, error: Option<&str>) -> Result<(), Error> {
        let sql = "UPDATE meetings SET error = ?2 WHERE id = ?1";
        self.conn.execute(sql, params![id, error])?;
        Ok(())
    }

    /// The voices of a meeting by their number.
    pub fn speakers(&self, meeting: &str) -> Result<Vec<Speaker>, Error> {
        let mut query = self.conn.prepare_cached(
            "SELECT s.speaker_label, count(*), (
                 SELECT substr(COALESCE(q.enhanced_text, q.text), 1, 140) FROM meeting_segments q
                 WHERE q.meeting_id = ?1 AND q.source = 'system' AND q.speaker_label = s.speaker_label
                 ORDER BY length(COALESCE(q.enhanced_text, q.text)) DESC LIMIT 1),
               n.display_name, n.merged_into, n.suggested_name
             FROM meeting_segments s LEFT JOIN meeting_speakers n
               ON n.meeting_id = s.meeting_id AND n.speaker_label = s.speaker_label
             WHERE s.meeting_id = ?1 AND s.source = 'system' AND s.speaker_label IS NOT NULL
             GROUP BY s.speaker_label ORDER BY CAST(s.speaker_label AS INTEGER), s.speaker_label",
        )?;
        let rows = query.query_map([meeting], |r| {
            Ok(Speaker {
                label: r.get(0)?,
                texts: r.get(1)?,
                quote: r.get(2)?,
                name: r.get(3)?,
                merged_into: r.get(4)?,
                suggested: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The person confirmed a name after the summary was written, so it can have older names.
    pub fn summary_has_old_names(&self, meeting: &str) -> Result<bool, Error> {
        let sql = "SELECT 1 FROM meeting_summaries m WHERE m.meeting_id = ?1 AND COALESCE(m.markdown, '') <> ''
               AND m.created_at < (SELECT MAX(s.confirmed_at) FROM meeting_speakers s WHERE s.meeting_id = ?1)";
        let found: Option<i64> = self
            .conn
            .query_row(sql, [meeting], |r| r.get(0))
            .optional()?;
        Ok(found.is_some())
    }

    /// The person names a voice. `None` takes the name away.
    pub fn name_speaker(
        &mut self,
        meeting: &str,
        label: &str,
        name: Option<&str>,
    ) -> Result<(), Error> {
        let name = name.map(str::trim);
        if name.is_some_and(|n| n.is_empty() || n.encode_utf16().count() > 80) {
            return Err(Error::Invalid("Write a name with at most 80 characters."));
        }
        self.known_speaker(meeting, label)?;
        let old = self.speaker(meeting, label)?;
        self.set_speaker(
            meeting,
            label,
            name,
            old.and_then(|r| r.merged_into).as_deref(),
            None,
        )
    }

    /// The person says that two voices are the same person. `None`: they are not.
    pub fn merge_speaker(
        &mut self,
        meeting: &str,
        label: &str,
        into: Option<&str>,
    ) -> Result<(), Error> {
        self.known_speaker(meeting, label)?;
        let mut target = None;
        if let Some(into) = into {
            self.known_speaker(meeting, into)?;
            // Never a chain: the voice at its end counts.
            let end = self.speaker(meeting, into)?.and_then(|r| r.merged_into);
            target = Some(end.unwrap_or(into.into()));
            if target.as_deref() == Some(label) {
                return Err(Error::Invalid("These are the same voice already."));
            }
        }
        let name = self.speaker(meeting, label)?.and_then(|r| r.name);
        self.set_speaker(
            meeting,
            label,
            name.as_deref(),
            target.as_deref(),
            target.as_deref(),
        )
    }

    fn known_speaker(&self, meeting: &str, label: &str) -> Result<(), Error> {
        let sql = "SELECT 1 FROM meeting_segments WHERE meeting_id = ?1 AND speaker_label = ?2 AND source = 'system'";
        match self.conn.prepare_cached(sql)?.exists([meeting, label])? {
            true => Ok(()),
            false => Err(Error::Invalid("This voice is not in the meeting any more.")),
        }
    }

    fn speaker(&self, meeting: &str, label: &str) -> Result<Option<SpeakerRow>, Error> {
        let rows = self.speaker_rows(meeting)?;
        Ok(rows.into_iter().find(|r| r.label == label))
    }

    /// `follow`: the voices that pointed to this one point there now.
    fn set_speaker(
        &mut self,
        meeting: &str,
        label: &str,
        name: Option<&str>,
        merged: Option<&str>,
        follow: Option<&str>,
    ) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        let now: i64 = tx.query_row(
            "SELECT CAST(unixepoch('subsec') * 1000 AS INTEGER)",
            [],
            |r| r.get(0),
        )?;
        if follow.is_some() {
            tx.execute(
                "UPDATE meeting_speakers SET merged_into = ?3, updated_at = ?4, confirmed_at = ?4
                 WHERE meeting_id = ?1 AND merged_into = ?2",
                params![meeting, label, follow, now],
            )?;
        }
        tx.execute(
            "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, merged_into, auto_assigned,
               auto_source, auto_confidence, updated_at, confirmed_at)
             VALUES (?1, ?2, ?3, ?4, 0, NULL, NULL, ?5, ?5)
             ON CONFLICT(meeting_id, speaker_label) DO UPDATE SET display_name = excluded.display_name,
               merged_into = excluded.merged_into, auto_assigned = 0, auto_source = NULL,
               auto_confidence = NULL, updated_at = excluded.updated_at, confirmed_at = excluded.confirmed_at",
            params![meeting, label, name, merged, now],
        )?;
        let sql = "UPDATE meetings SET speaker_names_lost = NULL WHERE id = ?1";
        tx.execute(sql, [meeting])?;
        tx.commit()?;
        Ok(())
    }

    /// Names of the person that the last run could not keep.
    pub fn lost_names(&self, meeting: &str) -> Result<Vec<String>, Error> {
        let sql = "SELECT speaker_names_lost FROM meetings WHERE id = ?1";
        let row = self
            .conn
            .query_row(sql, [meeting], |r| r.get(0))
            .optional()?;
        let json: Option<String> = row.flatten();
        Ok(json
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default())
    }
}
