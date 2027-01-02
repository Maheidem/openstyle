//! How a voice sounds (`people-insights.ts`), and the look for voices in older meetings (`library-scan.ts`).

use super::*;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

/// A sample begins a little before the text, and ends a little after it.
const AROUND: i64 = 150;
const LONGEST: i64 = 10_000;
const SHORTEST: i64 = 3_000;
/// Places of one voice, and meetings of one person, that the app listens to.
const PLACES: usize = 6;
const MEETINGS: usize = 5;
/// Below it, a person hears nothing.
const AUDIBLE: f64 = 150.0;

/// How loud a WAV file is, from each fourth sample.
fn loudness(wav: &[u8]) -> f64 {
    let sound = wav.get(44..).filter(|s| s.len() > 2).unwrap_or_default();
    let (mut sum, mut count) = (0.0, 0.0);
    for s in sound.chunks(8).filter(|s| s.len() > 1) {
        sum += f64::from(i16::from_le_bytes([s[0], s[1]])).powi(2);
        count += 1.0;
    }
    if count > 0.0 {
        f64::sqrt(sum / count)
    } else {
        0.0
    }
}

/// The first sound that a person can hear, else the loudest one.
fn best(all: impl Iterator<Item = Vec<u8>>) -> Option<Vec<u8>> {
    let mut best: Option<(f64, Vec<u8>)> = None;
    for sound in all {
        let loud = loudness(&sound);
        if loud >= AUDIBLE {
            return Some(sound);
        }
        if best.as_ref().is_none_or(|(l, _)| loud > *l) {
            best = Some((loud, sound));
        }
    }
    best.map(|(_, sound)| sound)
}

/// Some seconds of a voice.
fn sample(folder: &Path, texts: Vec<(i64, i64, String)>) -> Option<Vec<u8>> {
    let mut track = tracks::open(&folder.join(SOUND)).ok()?;
    let ms = track.ms();
    let rank = |(start, end, text): &(i64, i64, String)| match js::len(js::trim(text)) {
        0 => 2,
        12.. if (SHORTEST..=LONGEST).contains(&(end - start)) => 0,
        _ => 1,
    };
    let mut texts = texts;
    texts.sort_by_key(rank);
    let cuts = texts
        .into_iter()
        .take(PLACES)
        .filter_map(|(start, end, _)| {
            let from = (start - AROUND).max(0);
            let to = (end + AROUND).min(ms).min(from + LONGEST);
            (to > from).then(|| track.cut(from, to).ok()).flatten()
        });
    best(cuts)
}

/// The state of the look, and the wish to end it.
#[derive(Default)]
pub struct Scans(Mutex<(VoiceScan, bool)>);

impl Scans {
    fn now(&self) -> MutexGuard<'_, (VoiceScan, bool)> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn stopped(&self) -> bool {
        self.now().1
    }
}

impl Core {
    fn sample_of(&self, meeting: &str, label: &str) -> Result<Option<Vec<u8>>, CoreError> {
        let (row, texts) = {
            let db = self.db();
            let row = db.meeting(meeting).map_err(database)?;
            (row, db.longest_texts(meeting, label).map_err(database)?)
        };
        let folder = row
            .and_then(|r| r.audio_dir)
            .and_then(|f| self.meetings.own(meeting, &f));
        Ok(folder.and_then(|f| sample(&f, texts)))
    }

    /// Meetings with a sound of this app whose voices nobody looked at: id, title, folder.
    pub(super) fn not_looked_at(
        &self,
    ) -> Result<Vec<(String, Option<String>, PathBuf)>, CoreError> {
        let all = self.db().without_voices().map_err(database)?.into_iter();
        let all = all.filter_map(|(id, title, folder, _)| {
            let own = self.meetings.own(&id, &folder)?;
            own.join(SOUND).is_file().then_some((id, title, own))
        });
        Ok(all.collect())
    }

    /// The last part of a look: it learns the names that the person gave, and finds these persons. After a cancel, a
    /// part that did not end changes nothing.
    pub(super) fn use_voices(&self) -> Result<(), CoreError> {
        let stopped = || self.scans.stopped();
        let learned = self.together(|db| {
            let mut learned = 0;
            for (meeting, label, name) in db.to_learn(voices::LEARN_MS)? {
                if stopped() {
                    return Err(STOPPED);
                }
                learned += u32::from(
                    learn(db, &meeting, &label, &name, now_ms())?.0 == VoiceLearned::Learned,
                );
            }
            match stopped() {
                true => Err(STOPPED),
                false => Ok(learned),
            }
        })?;
        self.scans.now().0.learned = learned;
        let found = self.find_known(stopped)?;
        self.scans.now().0.found = found;
        Ok(())
    }

    async fn scan(self: &Arc<Self>) -> Result<(), CoreError> {
        let none = || CoreError::Setup {
            text: "This build of Openstyle cannot tell the speakers apart.".into(),
        };
        let diarizer = self.meetings.diarizer.as_ref().ok_or_else(none)?;
        let all = self.not_looked_at()?;
        self.scans.now().0.total = all.len() as u32;
        for (id, title, folder) in all {
            if self.scans.stopped() {
                return Ok(());
            }
            self.scans.now().0.title = Some(
                title
                    .filter(|t| !t.is_empty())
                    .unwrap_or("Untitled meeting".into()),
            );
            // Another job of this meeting looks for the voices itself, or the meeting is gone.
            if let Ok(slot) = self.slot(&id, MeetingJobKind::Speakers) {
                let look = async {
                    self.wait_for_dictation(&slot.job).await;
                    let track = folder.join(SOUND);
                    let ms = tracks::open(&track).ok()?.ms();
                    diarizer.voices(&track, ms).await
                };
                let stop = async {
                    while !self.scans.stopped() {
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    }
                };
                let heard = tokio::select! {
                    heard = slot.job.unless_cancelled(look) => heard.flatten(),
                    () = stop => return Ok(()),
                };
                // The texts and their labels stay as they are.
                if let Some(heard) = heard
                    && !self.scans.stopped()
                    && self.keep_voices(&id, &heard, false)?
                {
                    self.scans.now().0.heard += 1;
                }
            }
            self.scans.now().0.done += 1;
        }
        self.scans.now().0.title = None;
        self.use_voices()
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// Some seconds of this voice as a WAV file. `None`: its sound is not there any more.
    pub async fn voice_sample(
        &self,
        meeting: String,
        label: String,
    ) -> Result<Option<Vec<u8>>, CoreError> {
        let core = self.0.clone();
        let work = RT.spawn_blocking(move || core.sample_of(&meeting, &label));
        work.await.unwrap_or(Err(CoreError::Cancelled))
    }

    /// How this person sounds, from the newest meeting where a person can hear it.
    pub async fn person_sample(&self, id: String) -> Result<Option<Vec<u8>>, CoreError> {
        let core = self.0.clone();
        let work = RT.spawn_blocking(move || {
            let places: Vec<(String, String)> = {
                let db = core.db();
                let read = || {
                    let person = db.person(&id)?.ok_or(GONE)?;
                    let all = appearances(&db)?;
                    let own = of(&all, &all_names(&person), false).into_iter();
                    let own = own
                        .filter(|a| core.sounds().has(&a.meeting, a.audio_dir.as_deref(), SOUND));
                    Ok(own.map(|a| (a.meeting.clone(), a.label.clone())).collect())
                };
                read().map_err(database)?
            };
            let all = places
                .iter()
                .filter_map(|(m, l)| core.sample_of(m, l).ok().flatten());
            Ok(best(all.take(MEETINGS)))
        });
        work.await.unwrap_or(Err(CoreError::Cancelled))
    }

    /// Looks for the voices in meetings that are older than this function, learns the names that the person gave, and
    /// finds these persons in all meetings. A second one does not start.
    pub fn scan_voices(&self) -> Result<VoiceScan, CoreError> {
        let hold = self.0.meetings.hold()?;
        {
            let mut now = self.0.scans.now();
            if now.0.runs {
                return Ok(now.0.clone());
            }
            *now = (
                VoiceScan {
                    runs: true,
                    ..VoiceScan::default()
                },
                false,
            );
        }
        let core = self.0.clone();
        RT.spawn_blocking(move || {
            let _hold = hold;
            let end = RT.block_on(async {
                tokio::select! {
                    end = core.scan() => end,
                    () = core.meetings.stops() => Err(CoreError::Cancelled),
                }
            });
            let mut now = core.scans.now();
            now.0.runs = false;
            now.0.title = None;
            now.0.ended = Some(match end {
                _ if now.1 => ScanEnd::Cancelled,
                Ok(()) => ScanEnd::Done,
                Err(CoreError::Cancelled) => ScanEnd::Cancelled,
                Err(_) => ScanEnd::Failed,
            });
        });
        Ok(self.voice_scan())
    }

    pub fn voice_scan(&self) -> VoiceScan {
        self.0.scans.now().0.clone()
    }

    /// What it heard until now stays.
    pub fn cancel_voice_scan(&self) {
        self.0.scans.now().1 = true;
    }
}
