//! The rows about persons and their voices (`speaker-auto-id.ts`, `people-insights.ts`).

use crate::{Db, Error};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};

/// A person whose voice the app knows: a row of `speaker_voiceprints`.
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// The name in its simple form. No two persons have the same.
    pub norm: String,
    /// JSON
    pub aliases: String,
    pub is_owner: bool,
    pub vector: Vec<u8>,
    pub samples: i64,
    pub speech_ms: i64,
    pub updated_at: i64,
    pub created_at: i64,
}

/// A voice of a meeting, as the diarizer heard it.
#[derive(Clone, Debug)]
pub struct VoiceRow {
    pub label: String,
    pub vector: Vec<u8>,
    pub speech_ms: i64,
}

/// A voice of a meeting with its name, its meeting and its folder.
#[derive(Clone, Debug)]
pub struct Appearance {
    pub meeting: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    pub duration_ms: i64,
    pub audio_dir: Option<String>,
    pub folder: Option<(String, String)>,
    pub label: String,
    pub name: Option<String>,
    pub suggested: Option<String>,
    pub confirmed_at: Option<i64>,
    pub source: Option<String>,
    pub confidence: Option<f64>,
}

/// A voice that has no name yet.
#[derive(Clone, Debug)]
pub struct Unknown {
    pub meeting: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    pub audio_dir: Option<String>,
    pub folder: Option<String>,
    pub voice: VoiceRow,
}

/// What a model wrote about a person, and the notes of the person at this Mac: a row of `person_dossiers`.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub input_hash: String,
    pub role: String,
    /// JSON: what the person knows, the style, and what is to do for both.
    pub sections: [String; 4],
    pub notes: String,
    /// JSON: the keys of the items that went away.
    pub gone: String,
    pub meetings: i64,
    /// `None`: no model wrote yet.
    pub written_at: Option<i64>,
}

impl Default for Profile {
    fn default() -> Self {
        let none = || String::from("[]");
        Self {
            input_hash: String::new(),
            role: String::new(),
            sections: [none(), none(), none(), none()],
            notes: String::new(),
            gone: none(),
            meetings: 0,
            written_at: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct NamedVoice {
    pub meeting: String,
    pub label: String,
    pub name: String,
    pub title: Option<String>,
    pub started_at: i64,
    pub folder: Option<String>,
    pub summary: Option<String>,
}

pub const GONE: Error = Error::Invalid("This person is not there any more.");

const PERSON: &str = "id, display_name, name_norm, aliases_json, COALESCE(is_owner, 0) AS is_owner, embedding, sample_count,
    total_speech_ms, updated_at, created_at";

fn person(r: &Row) -> rusqlite::Result<Person> {
    Ok(Person {
        id: r.get(0)?,
        name: r.get(1)?,
        norm: r.get(2)?,
        aliases: r.get(3)?,
        is_owner: r.get(4)?,
        vector: r.get(5)?,
        samples: r.get(6)?,
        speech_ms: r.get(7)?,
        updated_at: r.get(8)?,
        created_at: r.get(9)?,
    })
}

impl Db {
    /// The person at this Mac first, then the ones that changed last.
    pub fn persons(&self) -> Result<Vec<Person>, Error> {
        let sql = format!(
            "SELECT {PERSON} FROM speaker_voiceprints
             ORDER BY COALESCE(is_owner, 0) DESC, updated_at DESC, display_name COLLATE NOCASE ASC"
        );
        let mut rows = self.conn.prepare_cached(&sql)?;
        Ok(rows.query_map([], person)?.collect::<Result<_, _>>()?)
    }

    pub fn person(&self, id: &str) -> Result<Option<Person>, Error> {
        let sql = format!("SELECT {PERSON} FROM speaker_voiceprints WHERE id = ?1");
        Ok(self.conn.query_row(&sql, [id], person).optional()?)
    }

    pub fn person_named(&self, norm: &str) -> Result<Option<Person>, Error> {
        let sql = format!("SELECT {PERSON} FROM speaker_voiceprints WHERE name_norm = ?1");
        Ok(self.conn.query_row(&sql, [norm], person).optional()?)
    }

    /// A new one, or all about a known one.
    pub fn save_person(&self, p: &Person) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO speaker_voiceprints (id, display_name, name_norm, aliases_json, is_owner, embedding, sample_count,
               total_speech_ms, updated_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET display_name = excluded.display_name, name_norm = excluded.name_norm,
               aliases_json = excluded.aliases_json, is_owner = excluded.is_owner, embedding = excluded.embedding,
               sample_count = excluded.sample_count, total_speech_ms = excluded.total_speech_ms,
               updated_at = excluded.updated_at",
            params![p.id, p.name, p.norm, p.aliases, p.is_owner, p.vector, p.samples, p.speech_ms, p.updated_at, p.created_at],
        )?;
        Ok(())
    }

    /// The names in the meetings stay.
    pub fn delete_person(&self, id: &str) -> Result<bool, Error> {
        let sql = "DELETE FROM speaker_voiceprints WHERE id = ?1";
        Ok(self.conn.execute(sql, [id])? > 0)
    }

    /// `None`: nobody is the person at this Mac.
    pub fn set_owner(&self, id: Option<&str>) -> Result<(), Error> {
        let sql =
            "UPDATE speaker_voiceprints SET is_owner = (id IS ?1) WHERE is_owner <> (id IS ?1)";
        self.conn.execute(sql, [id])?;
        Ok(())
    }

    pub fn voices(&self, meeting: &str) -> Result<Vec<VoiceRow>, Error> {
        let sql = "SELECT speaker_label, embedding, speech_ms FROM meeting_speaker_embeddings WHERE meeting_id = ?1";
        let row = |r: &Row| {
            Ok(VoiceRow {
                label: r.get(0)?,
                vector: r.get(1)?,
                speech_ms: r.get(2)?,
            })
        };
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows.query_map([meeting], row)?.collect::<Result<_, _>>()?)
    }

    /// The labels of this meeting are new ones, so what the person said about the old ones is about nobody.
    pub fn forget_marks(&self, meeting: &str) -> Result<(), Error> {
        for table in ["meeting_speaker_noise", "speaker_voiceprint_rejections"] {
            let sql = format!("DELETE FROM {table} WHERE meeting_id = ?1");
            self.conn.execute(&sql, [meeting])?;
        }
        Ok(())
    }

    /// The voices whose label no text of the meeting has any more, and what the person said about them.
    pub fn forget_old_voices(&self, meeting: &str) -> Result<(), Error> {
        for table in [
            "meeting_speaker_embeddings",
            "meeting_speaker_noise",
            "speaker_voiceprint_rejections",
        ] {
            let sql = format!(
                "DELETE FROM {table} WHERE meeting_id = ?1 AND speaker_label NOT IN
                   (SELECT speaker_label FROM meeting_segments
                     WHERE meeting_id = ?1 AND source = 'system' AND speaker_label IS NOT NULL)"
            );
            self.conn.execute(&sql, [meeting])?;
        }
        Ok(())
    }

    /// The texts of the others: the start, the end and the label.
    pub fn labelled_texts(&self, meeting: &str) -> Result<Vec<(i64, i64, String)>, Error> {
        let sql = "SELECT start_ms, end_ms, speaker_label FROM meeting_segments
            WHERE meeting_id = ?1 AND source = 'system' AND speaker_label IS NOT NULL ORDER BY start_ms, idx";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([meeting], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// All voices of a meeting, in the place of the older ones.
    pub fn save_voices(&self, meeting: &str, voices: &[VoiceRow], now: i64) -> Result<(), Error> {
        let sql = "DELETE FROM meeting_speaker_embeddings WHERE meeting_id = ?1";
        self.conn.execute(sql, [meeting])?;
        for v in voices {
            self.conn.execute(
                "INSERT INTO meeting_speaker_embeddings (meeting_id, speaker_label, embedding, speech_ms, created_at)
                 SELECT ?1, ?2, ?3, ?4, ?5 WHERE NOT EXISTS
                   (SELECT 1 FROM meeting_speaker_noise WHERE meeting_id = ?1 AND speaker_label = ?2)",
                params![meeting, v.label, v.vector, v.speech_ms, now],
            )?;
        }
        Ok(())
    }

    /// A person has these voices in the numbers now.
    pub fn set_learned(&self, meeting: &str, labels: &[String], now: i64) -> Result<(), Error> {
        let sql = "UPDATE meeting_speaker_embeddings SET enrolled_at = ?3 WHERE meeting_id = ?1 AND speaker_label = ?2";
        for label in labels {
            self.conn.execute(sql, params![meeting, label, now])?;
        }
        Ok(())
    }

    /// The voices that the person confirmed, with enough speech, and that no person has in the numbers yet.
    pub fn to_learn(&self, least_ms: i64) -> Result<Vec<(String, String, String)>, Error> {
        let sql = "SELECT e.meeting_id, e.speaker_label, ms.display_name FROM meeting_speaker_embeddings e
            JOIN meeting_speakers ms ON ms.meeting_id = e.meeting_id AND ms.speaker_label = e.speaker_label
            WHERE e.enrolled_at IS NULL AND e.speech_ms >= ?1 AND ms.confirmed_at IS NOT NULL
              AND ms.display_name IS NOT NULL AND TRIM(ms.display_name) != ''";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([least_ms], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// All voices with a row, the newest meeting first.
    pub fn appearances(&self) -> Result<Vec<Appearance>, Error> {
        let sql = "SELECT ms.meeting_id, m.title, m.started_at, COALESCE(m.duration_ms, 0), m.audio_dir, m.folder_id, f.name,
              ms.speaker_label, ms.display_name, ms.suggested_name, ms.confirmed_at, ms.auto_source, ms.auto_confidence
            FROM meeting_speakers ms JOIN meetings m ON m.id = ms.meeting_id
            LEFT JOIN meeting_folders f ON f.id = m.folder_id ORDER BY m.started_at DESC";
        let row = |r: &Row| {
            let folder: Option<String> = r.get(5)?;
            Ok(Appearance {
                meeting: r.get(0)?,
                title: r.get(1)?,
                started_at: r.get(2)?,
                duration_ms: r.get(3)?,
                audio_dir: r.get(4)?,
                folder: folder.zip(r.get(6)?),
                label: r.get(7)?,
                name: r.get(8)?,
                suggested: r.get(9)?,
                confirmed_at: r.get(10)?,
                source: r.get(11)?,
                confidence: r.get(12)?,
            })
        };
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows.query_map([], row)?.collect::<Result<_, _>>()?)
    }

    /// A name that the app found, and that waits for the person. The surest first.
    pub fn open_suggestions(&self) -> Result<Vec<Appearance>, Error> {
        let sql = "SELECT ms.meeting_id, m.title, m.started_at, m.audio_dir, f.name, ms.speaker_label, ms.suggested_name,
              ms.auto_confidence, ms.auto_source
            FROM meeting_speakers ms JOIN meetings m ON m.id = ms.meeting_id LEFT JOIN meeting_folders f ON f.id = m.folder_id
            LEFT JOIN meeting_speaker_noise n ON n.meeting_id = ms.meeting_id AND n.speaker_label = ms.speaker_label
            WHERE ms.confirmed_at IS NULL AND n.meeting_id IS NULL
              AND (ms.display_name IS NULL OR TRIM(ms.display_name) = '')
              AND ms.suggested_name IS NOT NULL AND TRIM(ms.suggested_name) != ''
            ORDER BY COALESCE(ms.auto_confidence, 0) DESC, m.started_at DESC";
        let row = |r: &Row| {
            let folder: Option<String> = r.get(4)?;
            Ok(Appearance {
                meeting: r.get(0)?,
                title: r.get(1)?,
                started_at: r.get(2)?,
                duration_ms: 0,
                audio_dir: r.get(3)?,
                folder: folder.map(|f| (String::new(), f)),
                label: r.get(5)?,
                name: None,
                suggested: r.get(6)?,
                confirmed_at: None,
                source: r.get(8)?,
                confidence: r.get(7)?,
            })
        };
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows.query_map([], row)?.collect::<Result<_, _>>()?)
    }

    /// The voices without a name, with enough speech to know them again.
    pub fn unknown_voices(&self, least_ms: i64) -> Result<Vec<Unknown>, Error> {
        let sql = "SELECT e.meeting_id, m.title, m.started_at, m.audio_dir, f.name, e.speaker_label, e.embedding, e.speech_ms
            FROM meeting_speaker_embeddings e JOIN meetings m ON m.id = e.meeting_id
            LEFT JOIN meeting_folders f ON f.id = m.folder_id
            LEFT JOIN meeting_speakers ms ON ms.meeting_id = e.meeting_id AND ms.speaker_label = e.speaker_label
            LEFT JOIN meeting_speaker_noise n ON n.meeting_id = e.meeting_id AND n.speaker_label = e.speaker_label
            WHERE e.speech_ms >= ?1 AND n.meeting_id IS NULL
              AND (ms.display_name IS NULL OR TRIM(ms.display_name) = '') AND ms.confirmed_at IS NULL
            ORDER BY m.started_at DESC";
        let row = |r: &Row| {
            Ok(Unknown {
                meeting: r.get(0)?,
                title: r.get(1)?,
                started_at: r.get(2)?,
                audio_dir: r.get(3)?,
                folder: r.get(4)?,
                voice: VoiceRow {
                    label: r.get(5)?,
                    vector: r.get(6)?,
                    speech_ms: r.get(7)?,
                },
            })
        };
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows.query_map([least_ms], row)?.collect::<Result<_, _>>()?)
    }

    /// Meetings with a text whose voices the app never looked at: id, title, folder of the sound, duration.
    #[allow(clippy::type_complexity)]
    pub fn without_voices(&self) -> Result<Vec<(String, Option<String>, String, i64)>, Error> {
        let sql = "SELECT m.id, m.title, m.audio_dir, COALESCE(m.duration_ms, 0) FROM meetings m
            WHERE m.status IN ('transcribed', 'enhanced', 'summarized') AND m.audio_dir IS NOT NULL
              AND NOT EXISTS (SELECT 1 FROM meeting_speaker_embeddings e WHERE e.meeting_id = m.id)
            ORDER BY m.started_at DESC";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Meetings with a voice that has no name.
    pub fn with_open_voices(&self) -> Result<Vec<String>, Error> {
        let sql = "SELECT DISTINCT e.meeting_id FROM meeting_speaker_embeddings e
            LEFT JOIN meeting_speakers ms ON ms.meeting_id = e.meeting_id AND ms.speaker_label = e.speaker_label
            WHERE ms.confirmed_at IS NULL AND (ms.display_name IS NULL OR TRIM(ms.display_name) = '')";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// The voices of the others in the text of a meeting.
    pub fn voice_labels(&self, meeting: &str) -> Result<Vec<String>, Error> {
        let sql = "SELECT DISTINCT speaker_label FROM meeting_segments s
            WHERE meeting_id = ?1 AND source = 'system' AND speaker_label IS NOT NULL AND NOT EXISTS
              (SELECT 1 FROM meeting_speaker_noise n WHERE n.meeting_id = s.meeting_id AND n.speaker_label = s.speaker_label)";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([meeting], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// The speech of each voice in some meetings: meeting, label, milliseconds. `None`: no voice.
    pub fn speech_of(
        &self,
        meetings: &[String],
    ) -> Result<Vec<(String, Option<String>, i64)>, Error> {
        let sql = "SELECT meeting_id, speaker_label, SUM(MAX(0, end_ms - start_ms)) FROM meeting_segments
            WHERE meeting_id IN (SELECT value FROM json_each(?1)) GROUP BY meeting_id, speaker_label";
        let json = serde_json::to_string(meetings).unwrap_or_default();
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([json], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Persons of other meetings in the same folder. The person confirmed each name.
    pub fn regulars(&self, folder: &str, not: &str) -> Result<Vec<String>, Error> {
        let sql = "SELECT DISTINCT ms.display_name FROM meeting_speakers ms JOIN meetings m ON m.id = ms.meeting_id
            WHERE m.folder_id = ?1 AND m.id != ?2 AND ms.display_name IS NOT NULL AND trim(ms.display_name) != ''
              AND ms.confirmed_at IS NOT NULL";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([folder, not], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// The voices that the app gave a name by itself, or found a name for. Never over one that the person confirmed.
    pub fn name_by_voice(
        &self,
        meeting: &str,
        label: &str,
        name: &str,
        by: (&str, f64),
        now: i64,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, auto_assigned, auto_source, auto_confidence, updated_at)
             VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6) ON CONFLICT(meeting_id, speaker_label) DO UPDATE SET
               display_name = excluded.display_name, auto_assigned = 1, auto_source = excluded.auto_source,
               auto_confidence = excluded.auto_confidence, updated_at = excluded.updated_at
             WHERE meeting_speakers.confirmed_at IS NULL",
            params![meeting, label, name, by.0, by.1, now],
        )?;
        Ok(())
    }

    pub fn suggest_by_voice(
        &self,
        meeting: &str,
        label: &str,
        name: &str,
        why: &str,
        now: i64,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO meeting_speakers (meeting_id, speaker_label, suggested_name, suggested_evidence, suggested_kind, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'name', ?5) ON CONFLICT(meeting_id, speaker_label) DO UPDATE SET
               suggested_name = excluded.suggested_name, suggested_evidence = excluded.suggested_evidence,
               suggested_kind = 'name', updated_at = excluded.updated_at
             WHERE meeting_speakers.confirmed_at IS NULL
               AND (meeting_speakers.display_name IS NULL OR meeting_speakers.auto_assigned = 1)",
            params![meeting, label, name, why, now],
        )?;
        Ok(())
    }

    /// The person says who it is.
    pub fn confirm_voice(
        &self,
        meeting: &str,
        label: &str,
        name: &str,
        now: i64,
    ) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, suggested_name, confirmed_at, auto_assigned,
               auto_source, auto_confidence, updated_at) VALUES (?1, ?2, ?3, NULL, ?4, 0, NULL, NULL, ?4)
             ON CONFLICT(meeting_id, speaker_label) DO UPDATE SET display_name = excluded.display_name, suggested_name = NULL,
               confirmed_at = excluded.confirmed_at, auto_assigned = 0, auto_source = NULL, auto_confidence = NULL,
               updated_at = excluded.updated_at",
            params![meeting, label, name, now],
        )?;
        Ok(())
    }

    /// Nobody knows who it is any more.
    pub fn forget_voice(&self, meeting: &str, label: &str, now: i64) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE meeting_speakers SET display_name = NULL, suggested_name = NULL, suggested_evidence = NULL,
               suggested_kind = NULL, confirmed_at = NULL, auto_assigned = 0, auto_source = NULL, auto_confidence = NULL,
               updated_at = ?3 WHERE meeting_id = ?1 AND speaker_label = ?2",
            params![meeting, label, now],
        )?;
        Ok(())
    }

    /// Only the name that the app found.
    pub fn forget_suggestion(&self, meeting: &str, label: &str, now: i64) -> Result<bool, Error> {
        let changed = self.conn.execute(
            "UPDATE meeting_speakers SET suggested_name = NULL, auto_source = NULL, auto_confidence = NULL, updated_at = ?3
             WHERE meeting_id = ?1 AND speaker_label = ?2 AND confirmed_at IS NULL",
            params![meeting, label, now],
        )?;
        Ok(changed > 0)
    }

    /// It is no speech: the app never looks at it again.
    pub fn set_noise(&self, meeting: &str, label: &str, now: i64) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR IGNORE INTO meeting_speaker_noise (meeting_id, speaker_label, created_at) VALUES (?1, ?2, ?3)",
            params![meeting, label, now],
        )?;
        let sql =
            "DELETE FROM meeting_speaker_embeddings WHERE meeting_id = ?1 AND speaker_label = ?2";
        self.conn.execute(sql, [meeting, label])?;
        self.forget_voice(meeting, label, now)
    }

    /// The other voices that are the same person as this one.
    pub fn merged_into(&self, meeting: &str, label: &str) -> Result<Vec<String>, Error> {
        let sql =
            "SELECT speaker_label FROM meeting_speakers WHERE meeting_id = ?1 AND merged_into = ?2";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([meeting, label], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// In this meeting, this voice is not that person.
    pub fn reject(&self, meeting: &str, label: &str, person: &str, now: i64) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR IGNORE INTO speaker_voiceprint_rejections (meeting_id, speaker_label, voiceprint_id, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![meeting, label, person, now],
        )?;
        Ok(())
    }

    pub fn accept(&self, meeting: &str, label: &str, person: &str) -> Result<(), Error> {
        let sql = "DELETE FROM speaker_voiceprint_rejections WHERE meeting_id = ?1 AND speaker_label = ?2 AND voiceprint_id = ?3";
        self.conn.execute(sql, [meeting, label, person])?;
        Ok(())
    }

    pub fn rejected(&self, meeting: &str) -> Result<Vec<(String, String)>, Error> {
        let sql = "SELECT speaker_label, voiceprint_id FROM speaker_voiceprint_rejections WHERE meeting_id = ?1";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([meeting], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    /// What belongs to `from` belongs to `to` now, before `from` goes.
    pub fn give_over(&self, from: &Person, to: &Person, now: i64) -> Result<(), Error> {
        self.conn.execute(
            "INSERT OR IGNORE INTO speaker_voiceprint_rejections (meeting_id, speaker_label, voiceprint_id, created_at)
             SELECT meeting_id, speaker_label, ?1, created_at FROM speaker_voiceprint_rejections WHERE voiceprint_id = ?2",
            [&to.id, &from.id],
        )?;
        self.conn.execute(
            "UPDATE meeting_speakers SET display_name = ?1, updated_at = ?2 WHERE LOWER(TRIM(display_name)) = ?3",
            params![to.name, now, from.norm],
        )?;
        // No model can write the own notes again, so those of both stay.
        let notes =
            |p: &Person| Ok::<_, Error>(self.profile(&p.id)?.map_or(String::new(), |p| p.notes));
        let all = [notes(to)?, notes(from)?];
        if !all[1].trim().is_empty() {
            let all: Vec<&str> = all
                .iter()
                .map(|n| n.trim())
                .filter(|n| !n.is_empty())
                .collect();
            let own = self.profile(&to.id)?.unwrap_or_default();
            let notes = all.join("\n\n");
            self.save_profile(&to.id, &Profile { notes, ..own }, now)?;
        }
        Ok(())
    }

    /// Pairs of persons that are not the same. The smaller id is first.
    pub fn different_persons(&self) -> Result<Vec<(String, String)>, Error> {
        let mut rows = self
            .conn
            .prepare_cached("SELECT vp_a, vp_b FROM voiceprint_pair_dismissals")?;
        Ok(rows
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    pub fn set_different(&self, a: &str, b: &str, now: i64) -> Result<(), Error> {
        let sql = "INSERT OR IGNORE INTO voiceprint_pair_dismissals (vp_a, vp_b, created_at) VALUES (?1, ?2, ?3)";
        self.conn.execute(sql, params![a.min(b), a.max(b), now])?;
        Ok(())
    }

    /// Each name that the person confirmed: meeting, label, name.
    pub fn confirmed_names(&self) -> Result<Vec<(String, String, String)>, Error> {
        let sql = "SELECT meeting_id, speaker_label, display_name FROM meeting_speakers
            WHERE confirmed_at IS NOT NULL AND display_name IS NOT NULL AND TRIM(display_name) != ''";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?)
    }

    /// The name of a voice, the name that the app found, and when the person confirmed it.
    #[allow(clippy::type_complexity)]
    pub fn voice_names(
        &self,
        meeting: &str,
        label: &str,
    ) -> Result<Option<(Option<String>, Option<String>, Option<i64>)>, Error> {
        let sql = "SELECT display_name, suggested_name, confirmed_at FROM meeting_speakers WHERE meeting_id = ?1 AND speaker_label = ?2";
        let row = |r: &Row| Ok((r.get(0)?, r.get(1)?, r.get(2)?));
        Ok(self.conn.query_row(sql, [meeting, label], row).optional()?)
    }

    /// Also those that the person confirmed without a name, for example as the same voice as another one.
    pub fn confirmed_labels(&self, meeting: &str) -> Result<Vec<String>, Error> {
        let sql = "SELECT speaker_label FROM meeting_speakers WHERE meeting_id = ?1 AND confirmed_at IS NOT NULL";
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows
            .query_map([meeting], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// The title of the event, else the own one.
    pub fn title_for_voices(&self, meeting: &str) -> Result<Option<String>, Error> {
        let sql = "SELECT COALESCE(NULLIF(calendar_title, ''), title) FROM meetings WHERE id = ?1";
        Ok(self
            .conn
            .query_row(sql, [meeting], |r| r.get(0))
            .optional()?
            .flatten())
    }

    /// In the order of the table.
    pub fn persons_by_row(&self) -> Result<Vec<Person>, Error> {
        let sql = format!("SELECT {PERSON} FROM speaker_voiceprints");
        let mut rows = self.conn.prepare_cached(&sql)?;
        Ok(rows.query_map([], person)?.collect::<Result<_, _>>()?)
    }

    /// All of `work` or nothing of it. It writes from its start: when another program writes now, SQLite waits for that
    /// one only here, and not at the first change after a read.
    pub fn together<T>(&self, work: impl FnOnce(&Self) -> Result<T, Error>) -> Result<T, Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let done = work(self)?;
        tx.commit()?;
        Ok(done)
    }

    pub fn profile(&self, person: &str) -> Result<Option<Profile>, Error> {
        let sql = "SELECT input_hash, role_summary, expertise_json, style_json, open_loops_theirs_json, open_loops_yours_json,
              user_notes, dismissed_keys_json, meeting_count_processed, generated_at FROM person_dossiers WHERE voiceprint_id = ?1";
        let row = |r: &Row| {
            Ok(Profile {
                input_hash: r.get(0)?,
                role: r.get(1)?,
                sections: [r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?],
                notes: r.get(6)?,
                gone: r.get(7)?,
                meetings: r.get(8)?,
                written_at: r.get(9)?,
            })
        };
        Ok(self.conn.query_row(sql, [person], row).optional()?)
    }

    /// All but the time. An error when the person went away in the meantime: then nothing is saved.
    pub fn save_profile(&self, person: &str, p: &Profile, now: i64) -> Result<(), Error> {
        let [expertise, style, theirs, yours] = &p.sections;
        let saved = self.conn.execute(
            "INSERT INTO person_dossiers (voiceprint_id, input_hash, role_summary, expertise_json, style_json,
               open_loops_theirs_json, open_loops_yours_json, user_notes, dismissed_keys_json, meeting_count_processed,
               generated_at, updated_at)
             SELECT id, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12 FROM speaker_voiceprints WHERE id = ?1
             ON CONFLICT(voiceprint_id) DO UPDATE SET input_hash = excluded.input_hash, role_summary = excluded.role_summary,
               expertise_json = excluded.expertise_json, style_json = excluded.style_json,
               open_loops_theirs_json = excluded.open_loops_theirs_json, open_loops_yours_json = excluded.open_loops_yours_json,
               user_notes = excluded.user_notes, dismissed_keys_json = excluded.dismissed_keys_json,
               meeting_count_processed = excluded.meeting_count_processed, generated_at = excluded.generated_at,
               updated_at = excluded.updated_at",
            params![person, p.input_hash, p.role, expertise, style, theirs, yours, p.notes, p.gone, p.meetings, p.written_at, now],
        )?;
        match saved {
            0 => Err(GONE),
            _ => Ok(()),
        }
    }

    /// Each voice with a name, and what the meeting says. The oldest meeting first.
    pub fn named_voices(&self) -> Result<Vec<NamedVoice>, Error> {
        let sql = "SELECT ms.meeting_id, ms.speaker_label, ms.display_name, m.title, m.started_at, f.name, s.markdown
            FROM meeting_speakers ms JOIN meetings m ON m.id = ms.meeting_id LEFT JOIN meeting_folders f ON f.id = m.folder_id
            LEFT JOIN meeting_summaries s ON s.meeting_id = m.id
            WHERE ms.display_name IS NOT NULL AND TRIM(ms.display_name) != '' ORDER BY m.started_at ASC";
        let row = |r: &Row| {
            Ok(NamedVoice {
                meeting: r.get(0)?,
                label: r.get(1)?,
                name: r.get(2)?,
                title: r.get(3)?,
                started_at: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                folder: r.get(5)?,
                summary: r.get(6)?,
            })
        };
        let mut rows = self.conn.prepare_cached(sql)?;
        Ok(rows.query_map([], row)?.collect::<Result<_, _>>()?)
    }

    /// The longest texts of these voices.
    pub fn quotes(
        &self,
        meeting: &str,
        labels: &[String],
        most: usize,
    ) -> Result<Vec<String>, Error> {
        let sql = "SELECT COALESCE(NULLIF(TRIM(enhanced_text), ''), text) FROM meeting_segments
            WHERE meeting_id = ?1 AND speaker_label IN (SELECT value FROM json_each(?2)) AND TRIM(text) != ''
            ORDER BY LENGTH(text) DESC LIMIT ?3";
        let labels = serde_json::to_string(labels).unwrap_or_default();
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map(params![meeting, labels, most as i64], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The longest texts of a voice: start, end, text.
    pub fn longest_texts(
        &self,
        meeting: &str,
        label: &str,
    ) -> Result<Vec<(i64, i64, String)>, Error> {
        let sql = "SELECT start_ms, end_ms, text FROM meeting_segments WHERE meeting_id = ?1 AND source = 'system'
              AND speaker_label = ?2 AND end_ms > start_ms ORDER BY (end_ms - start_ms) DESC LIMIT 20";
        let mut rows = self.conn.prepare_cached(sql)?;
        let rows = rows.query_map([meeting, label], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
