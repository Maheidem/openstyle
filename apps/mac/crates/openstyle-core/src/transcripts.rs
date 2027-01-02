//! From the sound of a meeting to its transcript, and the names of the voices.

use crate::{Core, OpenstyleCore, RT, database, dictation::keep, meetings::run};
use openstyle_db::{Label, Model, Part, Segment, SpeakerRow, Split};
use openstyle_meetings::{
    align,
    carry::{self, Said},
    diarize::{self, Voices as Heard, Winner},
    language,
    merge::{self, Channel, Merged, Speaker},
    names::{self, Known},
    segmenter::{self, Chunk, Span, Turn},
    terms, tracks,
    transcribe::{self, Done, Ear, Fault, Lane, State, Work},
    works::Hold,
};
use openstyle_model::*;
use openstyle_providers::{
    bias::{self, Hint},
    data::DATA,
    gateway::Place,
    http::{Endpoint, Error},
    js,
    language::stored_languages,
    local::Keep,
    speech,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::watch;

const CANCELLED: &str = "Cancelled by user";

/// The work on the meetings. One meeting has at most one job.
pub struct Jobs {
    running: Mutex<HashMap<String, Arc<Job>>>,
    /// The last dictation that the jobs saw.
    dictated: Mutex<Option<Instant>>,
    /// A meeting goes on after so much time without a dictation.
    idle: Duration,
    /// Before a second try of the same piece.
    again: Duration,
    aligner: Mutex<Wanted>,
}

/// Who wants the download of the aligner.
#[derive(Default)]
enum Wanted {
    #[default]
    Nobody,
    /// It ends when the person cancels all these meetings.
    By(HashSet<String>),
    /// One of them came to its end, so the next meetings can use it.
    Kept,
}

pub(crate) struct Job {
    now: Mutex<MeetingJob>,
    /// How many of its questions stand in line, and how many run.
    places: Mutex<(usize, usize)>,
    cancel: watch::Sender<bool>,
    work: Mutex<Option<tokio::task::AbortHandle>>,
    /// The transcription came to its end, and whether the person cancelled it. Enhance can go on in this job.
    heard: OnceLock<bool>,
}

impl Job {
    pub(crate) fn new(kind: MeetingJobKind) -> Arc<Self> {
        Arc::new(Self {
            now: Mutex::new(MeetingJob::new(kind)),
            places: Mutex::default(),
            cancel: watch::Sender::new(false),
            work: Mutex::default(),
            heard: OnceLock::new(),
        })
    }

    pub(crate) fn now(&self) -> MutexGuard<'_, MeetingJob> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn place(&self, place: Place, on: bool) {
        let mut places = self.places.lock().unwrap_or_else(|e| e.into_inner());
        let count = match place {
            Place::Line => &mut places.0,
            Place::Works => &mut places.1,
        };
        *count = if on { *count + 1 } else { *count - 1 };
    }

    /// As the person sees it.
    fn shown(&self) -> MeetingJob {
        let (line, works) = *self.places.lock().unwrap_or_else(|e| e.into_inner());
        MeetingJob {
            waits: line > 0 && works == 0,
            ..*self.now()
        }
    }

    pub(crate) fn cancelled(&self) -> bool {
        *self.cancel.borrow()
    }

    pub(crate) fn cancel(&self) {
        self.cancel.send_replace(true);
        self.now().cancelled = true;
    }

    /// Only as long as it transcribes. What comes after that in this job goes on.
    pub(crate) fn cancel_transcription(&self) {
        let mut now = self.now();
        if self.heard.get().is_none() {
            self.cancel.send_replace(true);
            now.cancelled = true;
        }
    }

    /// Under the same lock as the cancel, so that one of both is first. True: it was cancelled.
    pub(crate) fn ends_transcription(&self) -> bool {
        let now = self.now();
        *self.heard.get_or_init(|| now.cancelled)
    }

    /// `None`: it still transcribes.
    pub(crate) fn heard(&self) -> Option<bool> {
        self.heard.get().copied()
    }

    pub(crate) async fn cancel_comes(&self) {
        let _ = self.cancel.subscribe().wait_for(|c| *c).await;
    }

    /// `None`: somebody cancels. Then this work ends at once, and its program with it.
    pub(crate) async fn unless_cancelled<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let mut cancel = self.cancel.subscribe();
        tokio::select! {
            biased;
            _ = cancel.wait_for(|c| *c) => None,
            done = work => Some(done),
        }
    }
}

/// The place of a job. It is free again when this value goes, also after a panic.
pub(crate) struct Slot {
    core: Arc<Core>,
    id: String,
    pub(crate) job: Arc<Job>,
    /// The end of the app waits for it.
    _hold: Hold,
}

impl Slot {
    pub(crate) fn meeting(&self) -> &str {
        &self.id
    }

    /// The next work on the same meeting. The place is never free in between, and a cancel still counts.
    pub(crate) fn becomes(&self, kind: MeetingJobKind) {
        self.core.leave_aligner(&self.id, self.job.cancelled());
        let mut now = self.job.now();
        *now = MeetingJob {
            cancelled: now.cancelled,
            ..MeetingJob::new(kind)
        };
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.core.leave_aligner(&self.id, self.job.cancelled());
        self.core.jobs.running().remove(&self.id);
        self.core.search.changed(&self.id);
    }
}

impl Jobs {
    /// `quick`: in a test nobody waits so long.
    pub fn new(quick: bool) -> Self {
        Self {
            running: Mutex::default(),
            dictated: Mutex::default(),
            idle: Duration::from_millis(if quick { 600 } else { 15_000 }),
            again: Duration::from_millis(if quick { 20 } else { 1_000 }),
            aligner: Mutex::default(),
        }
    }

    fn running(&self) -> MutexGuard<'_, HashMap<String, Arc<Job>>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How long a meeting waits after a dictation.
    pub(crate) fn idle(&self) -> Duration {
        self.idle
    }

    /// A meeting that is transcribed now.
    pub fn transcribes(&self) -> Option<String> {
        let kinds = [MeetingJobKind::Transcribe, MeetingJobKind::Retry];
        let running = self.running();
        let mut all = running
            .iter()
            .filter(|(_, j)| kinds.contains(&j.now().kind));
        all.next().map(|(id, _)| id.clone())
    }

    /// Nothing works on a meeting.
    pub fn rest(&self) -> bool {
        self.running().is_empty()
    }

    /// All jobs, by the id of their meeting.
    pub(crate) fn shown(&self) -> Vec<(String, MeetingJob)> {
        let running = self.running();
        let all = running.iter().map(|(id, job)| (id.clone(), job.shown()));
        let mut all: Vec<_> = all.collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    pub fn is_free(&self, meeting: &str) -> bool {
        !self.running().contains_key(meeting)
    }

    /// This job, and not a later one of the same meeting.
    pub(crate) fn runs(&self, meeting: &str, job: &Arc<Job>) -> bool {
        self.running()
            .get(meeting)
            .is_some_and(|j| Arc::ptr_eq(j, job))
    }

    pub fn cancel(&self, meeting: &str) -> bool {
        self.running()
            .get(meeting)
            .inspect(|j| j.cancel())
            .is_some()
    }

    /// The app ends. A transcript that is not complete looks like a crash at the next start.
    pub fn stop(&self) {
        for job in self.running().values() {
            // A run of a language model is not cancelled: it goes on at the next start.
            let kind = job.now().kind;
            if !matches!(kind, MeetingJobKind::Enhance | MeetingJobKind::Summarize) {
                job.cancel();
            }
            if let Some(work) = &*job.work.lock().unwrap_or_else(|e| e.into_inner()) {
                work.abort();
            }
        }
    }
}

fn no_meeting() -> CoreError {
    invalid("This meeting is not there any more.")
}

pub(crate) fn invalid(text: &str) -> CoreError {
    CoreError::Invalid { text: text.into() }
}

fn failed(error: impl ToString) -> CoreError {
    let detail = error.to_string();
    CoreError::Transcription {
        text: "The transcription did not work.".into(),
        detail,
    }
}

/// The speech model with all that it needs for one meeting.
#[derive(Clone)]
struct Voice {
    core: Arc<Core>,
    job: Arc<Job>,
    model: Model,
    endpoint: Option<Endpoint>,
    /// `None`: the model finds it.
    language: Option<String>,
    primary: Option<String>,
    hint: Option<Hint>,
    mode: String,
    keep: Keep,
    /// A dictation needs the same program, so it comes first.
    yields: bool,
    /// The names of the meeting and the vocabulary.
    words: Vec<String>,
}

impl Ear for Voice {
    async fn hear(
        &self,
        sound: Vec<u8>,
        hint: bool,
        words: bool,
    ) -> Result<transcribe::Heard, Fault> {
        let request = speech::Request {
            provider: &self.model.provider,
            model: &self.model.id,
            endpoint: self.endpoint.clone(),
            audio: &sound,
            language: self.language.as_deref(),
            primary: self.primary.as_deref(),
            hint: self.hint.as_ref().filter(|_| hint),
            context: None,
            mode: &self.mode,
            keep: self.keep,
            words,
        };
        let heard = self.core.speech.transcribe(&request).await;
        heard
            .map(|h| transcribe::Heard {
                text: h.text,
                words: h.words,
            })
            .map_err(|e| match e {
                // The same answer for each piece.
                Error::Setup(_) | Error::Missing(_) | Error::Refused(_, 401 | 403 | 404, _) => {
                    Fault::Stop(e.words())
                }
                _ => Fault::Again,
            })
    }

    async fn turn(&self) {
        if self.yields {
            self.core.wait_for_dictation(&self.job).await;
        }
    }
}

/// How a piece with several voices gets a text for each.
enum Voices {
    /// The sound is cut where the voice changes, before the model hears it.
    Cut,
    /// The model tells the time of each word.
    Words,
    /// The aligner finds the time of each word. It needs the name of the language.
    Aligner(&'static str),
}

/// The parts of the texts with several voices, by the position of the piece.
type Parts = HashMap<usize, Vec<align::Part>>;

fn channel(source: &str) -> Channel {
    match source {
        "mic" => Channel::Mic,
        _ => Channel::System,
    }
}

fn source(channel: Channel) -> &'static str {
    match channel {
        Channel::Mic => "mic",
        Channel::System => "system",
    }
}

fn segment(meeting: &str, done: Done) -> Segment {
    let source = source(done.channel);
    let status = match done.state {
        State::Ok => "ok",
        State::Failed => "failed",
        State::Empty => "empty",
        State::Filtered => "filtered",
    };
    Segment {
        id: format!("{meeting}:{source}:{}", done.index),
        source: source.into(),
        start_ms: done.start_ms,
        end_ms: done.end_ms,
        text: done.text,
        status: status.into(),
        label: None,
        enhanced: None,
    }
}

/// The texts of the Mac with their voices.
fn said(segments: &[Segment]) -> Vec<Said> {
    let own = segments.iter().filter(|s| s.source == "system");
    let said = own.filter_map(|s| {
        Some(Said {
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            label: s.label.clone()?,
        })
    });
    said.collect()
}

fn carried(r: &SpeakerRow) -> carry::Row {
    let r = r.clone();
    carry::Row {
        speaker_label: r.label,
        display_name: r.name,
        suggested_name: r.suggested_name,
        suggested_evidence: r.suggested_evidence,
        suggested_kind: r.suggested_kind,
        merged_into: r.merged_into,
        confirmed_at: r.confirmed_at,
        updated_at: r.updated_at,
    }
}

fn kept(r: carry::Row) -> SpeakerRow {
    SpeakerRow {
        label: r.speaker_label,
        name: r.display_name,
        suggested_name: r.suggested_name,
        suggested_evidence: r.suggested_evidence,
        suggested_kind: r.suggested_kind,
        merged_into: r.merged_into,
        confirmed_at: r.confirmed_at,
        updated_at: r.updated_at,
    }
}

/// The pieces of one track. `None`: there is no such file.
async fn pieces(track: PathBuf, turns: Vec<Turn>) -> Result<Option<Vec<Chunk>>, CoreError> {
    let work = move || {
        let sound = tracks::read(&track)?;
        Ok(segmenter::segment(&sound.pcm, sound.rate, &turns))
    };
    match tokio::task::spawn_blocking(work).await.map_err(failed)? {
        Ok(chunks) => Ok(Some(chunks)),
        Err(e) if std::io::Error::kind(&e) == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failed(e)),
    }
}

impl Core {
    pub(crate) fn slot(
        self: &Arc<Self>,
        id: &str,
        kind: MeetingJobKind,
    ) -> Result<Slot, CoreError> {
        let mut running = self.jobs.running();
        if let Some(job) = running.get(id) {
            return Err(invalid(match job.now().kind {
                MeetingJobKind::Transcribe => "This meeting is transcribed now.",
                MeetingJobKind::Retry => "Openstyle tries the failed parts again now.",
                MeetingJobKind::Speakers => "Openstyle looks for the speakers now.",
                MeetingJobKind::Enhance => "Openstyle enhances this meeting now.",
                MeetingJobKind::Summarize => "Openstyle summarizes this meeting now.",
                MeetingJobKind::Title => "Openstyle writes a title for this meeting now.",
                MeetingJobKind::Delete => "This meeting is deleted now.",
            }));
        }
        let job = Job::new(kind);
        // `Jobs::stop` waits for this lock, so it sees each job that has its place.
        let hold = self.meetings.hold()?;
        running.insert(id.into(), job.clone());
        Ok(Slot {
            _hold: hold,
            core: self.clone(),
            id: id.into(),
            job,
        })
    }

    /// The folder of a meeting that can be transcribed. Only a folder of this app: the work writes there.
    /// Ask with the slot in hand. Before it, a delete can take the meeting away after the answer.
    fn sound_of(&self, id: &str) -> Result<PathBuf, CoreError> {
        let row = self.db().meeting(id).map_err(database)?;
        let row = row.ok_or_else(no_meeting)?;
        if row.state == openstyle_db::State::Recording {
            return Err(invalid("This meeting is still recorded."));
        }
        let folder = row
            .audio_dir
            .ok_or_else(|| invalid("The sound of this meeting is deleted."))?;
        let own = self.meetings.own(id, &folder);
        own.ok_or_else(|| invalid("The sound of this meeting belongs to another app."))
    }

    /// Starts the download of the aligner, or joins it.
    fn want_aligner(&self, id: &str) {
        let (provider, model) = ("local-mlx", &*DATA.aligner.id);
        // The download changes only under this lock, so a cancel is complete before the next wish.
        let mut wanted = self.jobs.aligner.lock().unwrap_or_else(|e| e.into_inner());
        let state = self.models.state(provider, model);
        let runs = matches!(
            state,
            Some(openstyle_providers::models::State::Downloading { .. })
        );
        if !runs && self.models.download(provider, model).is_err() {
            return;
        }
        match &mut *wanted {
            Wanted::By(all) => _ = all.insert(id.into()),
            Wanted::Kept if runs => {}
            Wanted::Nobody | Wanted::Kept => *wanted = Wanted::By(HashSet::from([id.into()])),
        }
    }

    /// The work on a meeting ends. When the person cancelled all meetings that wanted the aligner, its
    /// download ends too. That removes only the unfinished files of this app.
    fn leave_aligner(&self, id: &str, cancelled: bool) {
        let mut wanted = self.jobs.aligner.lock().unwrap_or_else(|e| e.into_inner());
        let Wanted::By(all) = &mut *wanted else {
            return;
        };
        if !all.remove(id) {
            return;
        }
        if !cancelled {
            *wanted = Wanted::Kept;
        } else if all.is_empty() {
            self.models.cancel("local-mlx", &DATA.aligner.id);
            *wanted = Wanted::Nobody;
        }
    }

    pub(crate) async fn wait_for_dictation(&self, job: &Job) {
        let last = || self.jobs.dictated.lock().unwrap_or_else(|e| e.into_inner());
        while !job.cancelled() {
            if self.dictates() {
                *last() = Some(Instant::now());
            } else if last().is_none_or(|l| l.elapsed() >= self.jobs.idle) {
                return;
            }
            tokio::time::sleep(self.jobs.idle.min(Duration::from_millis(500)) / 4).await;
        }
    }

    /// `old`: the model of the last run, for the pieces that failed in it.
    fn voice(
        self: &Arc<Self>,
        id: &str,
        job: &Arc<Job>,
        old: Option<(String, String)>,
    ) -> Result<Voice, CoreError> {
        let (settings, vocabulary, dictation, (guests, context)) = {
            let db = self.db();
            let read = || {
                Ok::<_, openstyle_db::Error>((
                    db.settings()?,
                    db.vocabulary_terms()?,
                    db.default_model("voice")?,
                    db.meeting_words(id)?,
                ))
            };
            read().map_err(database)?
        };
        let setting = |key: &str| settings.get(key).map(String::as_str);
        let own = setting("meeting_stt_model").and_then(|s| {
            let own: serde_json::Value = serde_json::from_str(s).ok()?;
            let text = |key: &str| {
                own[key]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned)
            };
            Some((text("provider")?, text("model_id")?))
        });
        let own = old.or(own).map(|(provider, id)| Model {
            name: id.clone(),
            provider,
            id,
        });
        let differs = |m: &Model| {
            let same = dictation
                .as_ref()
                .is_some_and(|d| d.provider == m.provider && d.id == m.id);
            !same
        };
        let model = own.or(dictation.clone()).ok_or_else(|| CoreError::Setup {
            text: "No voice model is set up yet.".into(),
        })?;
        let names = terms::of_meeting(setting("owner_name"), guests.as_deref(), context.as_deref());
        let terms: Vec<String> = vocabulary.iter().map(|(term, _)| term.clone()).collect();
        let words = terms::with_vocabulary(&names, &terms);
        let notes = bias::notes(&vocabulary);
        let languages = stored_languages(setting("languages"), setting("language"));
        Ok(Voice {
            endpoint: self.voice_endpoint(&model)?,
            language: languages.first().cloned(),
            primary: languages.first().cloned(),
            hint: bias::hint(&model.provider, &model.id, &words, false, notes.as_deref()),
            mode: match setting("asr_transcript_mode") {
                Some("verbatim") => "verbatim".into(),
                _ => "clean".into(),
            },
            keep: keep(&model.provider, setting),
            yields: match &*model.provider {
                "local-whisper" => true,
                "local-mlx" | "local-coreml" => differs(&model),
                _ => false,
            },
            core: self.clone(),
            job: job.clone(),
            model,
            words,
        })
    }

    /// The language of the whole meeting. The first run finds it, and it stays until the person changes it.
    async fn language(
        &self,
        id: &str,
        folder: &Path,
        voice: &Voice,
        mic: &[Chunk],
        system: &[Chunk],
    ) -> Result<Option<String>, CoreError> {
        let (known, declared) = {
            let db = self.db();
            let setting = |key| db.setting(key).map_err(database);
            let declared = stored_languages(
                setting("languages")?.as_deref(),
                setting("language")?.as_deref(),
            );
            (db.meeting_language(id).map_err(database)?, declared)
        };
        if known.is_some() || declared.is_empty() {
            return Ok(known);
        }
        let mut found = Some(declared[0].clone());
        // Its answer would be in the language that it got. The person can still choose another one.
        if declared.len() > 1 && !speech::finds_language(&voice.model.provider, &voice.model.id) {
            return Ok(found);
        }
        if declared.len() > 1
            && let Some((channel, span)) = segmenter::language_probe(mic, system)
        {
            let track = folder.join(if channel == Channel::Mic {
                tracks::MIC
            } else {
                tracks::SYSTEM
            });
            let sound = tracks::open(&track).and_then(|mut t| t.cut(span.start_ms, span.end_ms));
            let probe = Voice {
                language: None,
                ..voice.clone()
            };
            probe.turn().await;
            if voice.job.cancelled() {
                return Ok(found);
            }
            match probe.hear(sound.map_err(failed)?, false, false).await {
                Ok(heard) => found = language::detect(&heard.text, &declared).or(found),
                Err(Fault::Stop(text)) => return Err(CoreError::Setup { text }),
                // The provider did not answer: this run takes the first one, and the next one asks again.
                Err(Fault::Again) => return Ok(found),
            }
        }
        let db = self.db();
        db.set_meeting_language(id, found.as_deref())
            .map_err(database)?;
        Ok(found)
    }

    /// Gives the texts of the Mac their voices. `parts`: the texts that have several. Also the speakers of the old
    /// labels, as they were at this moment.
    fn label(
        &self,
        id: &str,
        heard: &Heard,
        mut parts: Parts,
        forget: bool,
    ) -> Result<Vec<SpeakerRow>, CoreError> {
        let voices = &heard.turns[..];
        let mut db = self.db();
        let mut texts = db.segments(id).map_err(database)?;
        texts.retain(|s| s.source == "system");
        // One numbering for all: "2" is the same person in a whole text and in a part.
        let mut rows = vec![];
        let mut winners: Vec<Option<Winner>> = vec![];
        for s in texts {
            let index = s.id.rsplit(':').next().and_then(|n| n.parse().ok());
            let parts = index
                .and_then(|n: usize| parts.remove(&n))
                .unwrap_or_default();
            if parts.is_empty() {
                let span = Span {
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                };
                winners.push(diarize::winner(span, voices));
            }
            winners.extend(parts.iter().map(|p| {
                Some(Winner {
                    speaker_id: p.speaker_id.clone(),
                    from_short_turn: false,
                })
            }));
            rows.push((s.id, parts));
        }
        let mut all = diarize::labels(&winners).into_iter();
        let (mut labels, mut splits) = (vec![], vec![]);
        for (id, parts) in rows {
            let mut label = || all.next().expect("one for each");
            if parts.is_empty() {
                labels.push(Label { id, label: label() });
                continue;
            }
            let part = |p: align::Part| Part {
                start_ms: p.start_ms,
                end_ms: p.end_ms,
                text: p.text,
                label: label(),
            };
            splits.push(Split {
                id,
                parts: parts.into_iter().map(part).collect(),
            });
        }
        let ms = |seconds: f64| js::round(seconds * 1000.0) as i64;
        let turns = diarize::long(voices).into_iter();
        let turns = turns.map(|t| {
            (
                t.speaker_id,
                ms(t.start_time_seconds),
                ms(t.end_time_seconds),
            )
        });
        let turns: Vec<_> = turns.collect();
        let before = db.speaker_rows(id).map_err(database)?;
        db.label_segments(id, &labels, &splits, &turns, forget)
            .map_err(database)?;
        drop(db);
        self.keep_voices(id, heard, true)?;
        Ok(before)
    }

    /// How the voices of this meeting are told apart. The aligner also needs a known language.
    fn ways(&self, voice: &Voice) -> Voices {
        let language = voice.language.as_deref().and_then(speech::aligner_language);
        match language {
            _ if speech::has_word_times(&voice.model.provider, &voice.model.id) => Voices::Words,
            Some(name) if self.speech.can_align() => Voices::Aligner(name),
            _ => Voices::Cut,
        }
    }

    /// Splits each text that several voices said. When something fails, the text stays whole.
    async fn split(
        &self,
        voice: &Voice,
        track: &Path,
        texts: Vec<Done>,
        turns: &[Turn],
        ways: &Voices,
    ) -> Parts {
        let mut parts = Parts::new();
        for mut done in texts {
            let Some(text) = done
                .text
                .filter(|_| align::is_mixed(done.start_ms, done.end_ms, turns))
            else {
                continue;
            };
            if let Voices::Aligner(language) = ways {
                // It takes the place of the speech model of a dictation, so it always waits for one.
                self.wait_for_dictation(&voice.job).await;
                if voice.job.cancelled() {
                    break;
                }
                let sound = tracks::open(track).and_then(|mut t| t.cut(done.start_ms, done.end_ms));
                let Ok(sound) = sound else { continue };
                let words = self
                    .speech
                    .align(&sound, &text, language, self.aligner_keep());
                let Some(words) = voice.job.unless_cancelled(words).await else {
                    self.speech.stop_align().await;
                    break;
                };
                done.words = words.unwrap_or_default();
            }
            let words = done.words.into_iter().map(|w| align::Word {
                text: w.text,
                start_ms: w.start * 1000.0,
                end_ms: w.end * 1000.0,
            });
            let split = align::split(
                done.start_ms,
                &words.collect::<Vec<_>>(),
                turns,
                Some(&text),
            );
            if split.parts.len() > 1 {
                parts.insert(done.index, split.parts);
            }
        }
        parts
    }

    fn aligner_keep(&self) -> Keep {
        let setting = self
            .db()
            .setting("mlx_asr_keep_alive_minutes")
            .ok()
            .flatten();
        keep("local-mlx", |_| setting.as_deref())
    }

    pub(crate) fn merged(&self, id: &str, folder: Option<&Path>) -> Result<Vec<Merged>, CoreError> {
        let db = self.db();
        let texts = db.segments(id).map_err(database)?;
        let vocabulary = db.vocabulary_terms().map_err(database)?;
        let vocabulary: Vec<String> = vocabulary.into_iter().map(|(term, _)| term).collect();
        let known = db.speaker_rows(id).map_err(database)?;
        drop(db);
        let some = |text: Option<String>| text.filter(|t| !t.is_empty());
        let of = |channel: Channel| {
            let own = texts
                .iter()
                .filter(move |s| s.source == source(channel) && s.status == "ok");
            let own = own.filter_map(|s| {
                Some(merge::Segment {
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                    text: some(s.text.clone())?,
                    speaker_label: some(s.label.clone()),
                    id: Some(s.id.clone()),
                    enhanced_text: some(s.enhanced.clone()),
                })
            });
            own.collect::<Vec<_>>()
        };
        let sync = folder.and_then(tracks::sync);
        let mut all = merge::merge(
            of(Channel::Mic),
            of(Channel::System),
            sync.as_ref(),
            &vocabulary,
        );
        let known = known.into_iter().map(|r| Known {
            speaker_label: r.label,
            display_name: r.name,
            merged_into: r.merged_into,
        });
        names::resolve(&mut all, &known.collect::<Vec<_>>());
        Ok(all)
    }

    /// `transcript.md` next to the sound, so that the folder is complete without the app. It is only a
    /// copy: when it fails, the transcript is still good.
    pub(crate) fn write_markdown(&self, id: &str, folder: &Path) {
        let Ok(all) = self.merged(id, Some(folder)) else {
            return;
        };
        let _ = fs::write(folder.join("transcript.md"), merge::markdown(&all, false));
        if all.iter().any(|m| m.segment.enhanced_text.is_some()) {
            let _ = fs::write(
                folder.join("transcript-enhanced.md"),
                merge::markdown(&all, true),
            );
        }
    }

    fn progress(&self, job: &Job, done: &Done) {
        let mut now = job.now();
        now.done += 1;
        now.failed += u32::from(done.state == State::Failed);
    }

    async fn transcribe(
        self: &Arc<Self>,
        slot: &Slot,
        folder: &Path,
        old: (Vec<Said>, Vec<SpeakerRow>),
    ) -> Result<Option<String>, CoreError> {
        let (id, job) = (&*slot.id, &slot.job);
        // First what the person must correct, before a long work.
        let mut voice = self.voice(id, job, None)?;
        self.db()
            .set_meeting_model(id, &voice.model.provider, &voice.model.id)
            .map_err(database)?;
        let own = folder.to_owned();
        // A track that cannot be repaired stays as it is, and `sync.json` says why.
        let _ = tokio::task::spawn_blocking(move || tracks::repair_system(&own)).await;
        let (mic_file, system_file) = (folder.join(tracks::MIC), folder.join(tracks::SYSTEM));

        let on = self
            .db()
            .setting("meeting_diarization_enabled")
            .map_err(database)?;
        let mut voices = None;
        if let Some(diarizer) = &self.meetings.diarizer
            && on.as_deref() != Some("false")
            && system_file.exists()
        {
            job.now().finds_speakers = true;
            voice.turn().await;
            let ms = tracks::open(&system_file).map_or(0, |t| t.ms());
            let found = job.unless_cancelled(diarizer.voices(&system_file, ms));
            voices = found.await.flatten();
            job.now().finds_speakers = false;
        }
        if job.cancelled() {
            return Ok(Some(CANCELLED.into()));
        }
        // The person is not asked: the first meeting gets the aligner in the background, for the next ones.
        let programs = self.models.programs();
        let native = speech::has_word_times(&voice.model.provider, &voice.model.id);
        if voices.is_some() && !native && programs.mlx.is_some() && !self.speech.can_align() {
            self.want_aligner(id);
        }
        let turns = voices
            .as_ref()
            .map(|v| diarize::long(&v.turns))
            .unwrap_or_default();
        let mic = pieces(mic_file.clone(), vec![]).await?;
        let system = pieces(system_file.clone(), vec![]).await?;
        if mic.is_none() && system.is_none() {
            return Err(invalid("The sound of this meeting is not there any more."));
        }
        let (mut mic, mut system) = (mic.unwrap_or_default(), system.unwrap_or_default());
        voice.language = self.language(id, folder, &voice, &mic, &system).await?;
        let ways = self.ways(&voice);
        if !turns.is_empty() && matches!(ways, Voices::Cut) {
            system = pieces(system_file.clone(), turns.clone())
                .await?
                .unwrap_or_default();
        }
        if let Some(diarizer) = &self.meetings.diarizer {
            for (chunks, file) in [(&mut mic, &mic_file), (&mut system, &system_file)] {
                if !chunks.is_empty() {
                    let ms = tracks::open(file).map_or(0, |t| t.ms());
                    let speech = job.unless_cancelled(diarizer.speech(file, ms)).await;
                    segmenter::attach_speech(chunks, speech.flatten().as_deref());
                }
            }
        }
        let total = mic.len() + system.len();
        job.now().total = total as u32;
        // The texts that can have several voices.
        let texts: Mutex<Vec<Done>> = Mutex::default();
        let words = !turns.is_empty() && matches!(ways, Voices::Words);
        self.hear(&voice, folder, (mic, system), words, |done| {
            self.progress(job, &done);
            let index = done.index;
            if done.channel == Channel::System && done.state == State::Ok {
                texts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(done.clone());
            }
            // A row that cannot be written is a piece that is not there: the error comes at the end.
            let _ = self.db().add_segment(id, index, &segment(id, done));
        })
        .await?;
        if job.cancelled() {
            return Ok(Some(CANCELLED.into()));
        }
        if self.db().segments(id).map_err(database)?.len() != total {
            return Err(failed("some rows are not written"));
        }
        // A cancel in this time ends the split, and the transcript is complete.
        let parts = match &voices {
            Some(_) if !matches!(ways, Voices::Cut) => {
                let texts = texts.into_inner().unwrap_or_else(|e| e.into_inner());
                self.split(&voice, &system_file, texts, &turns, &ways).await
            }
            _ => Parts::new(),
        };
        // The texts count more than who says them. Without the names, the page shows which ones are lost.
        let who = || -> Result<(), CoreError> {
            let meantime = match &voices {
                Some(voices) => self.label(id, voices, parts, false)?,
                None => {
                    let db = self.db();
                    db.forget_old_voices(id).map_err(database)?;
                    db.speaker_rows(id).map_err(database)?
                }
            };
            // What the person said while this ran is about the old labels, and newer than the old names.
            let mut known = old.1;
            known.retain(|o| !meantime.iter().any(|m| m.label == o.label));
            known.extend(meantime.iter().cloned());
            if known.is_empty() {
                return Ok(());
            }
            let new = said(&self.db().segments(id).map_err(database)?);
            let rows: Vec<carry::Row> = known.iter().map(carried).collect();
            let (rows, lost) = carry::carry(&rows, &carry::same(&old.0, &new));
            let rows: Vec<SpeakerRow> = rows.into_iter().map(kept).collect();
            self.db()
                .keep_speakers(id, &rows, lost, &meantime)
                .map_err(database)
        };
        if let Err(e) = who() {
            eprintln!("The speakers of a meeting were not saved: {e}");
        }
        // After the names that the person gave: they never change here.
        if voices.is_some() {
            self.look_for_persons(id);
        }
        let failed = job.now().failed;
        let error = (failed > 0).then(|| format!("{failed} of {total} chunks failed"));
        self.db()
            .end_transcript(id, true, error.as_deref())
            .map_err(database)?;
        Ok(None)
    }

    async fn hear(
        &self,
        voice: &Voice,
        folder: &Path,
        (mic, system): (Vec<Chunk>, Vec<Chunk>),
        words: bool,
        done: impl Fn(Done) + Sync,
    ) -> Result<(), CoreError> {
        let mut lanes = vec![];
        for (channel, name, chunks) in [
            (Channel::Mic, tracks::MIC, mic),
            (Channel::System, tracks::SYSTEM, system),
        ] {
            if !chunks.is_empty() {
                let track = tracks::open(&folder.join(name)).map_err(failed)?;
                lanes.push(Lane {
                    channel,
                    track,
                    words: words && channel == Channel::System,
                    chunks,
                });
            }
        }
        let work = Work {
            ear: voice,
            vocabulary: &voice.words,
            cancelled: &|| voice.job.cancelled(),
            wait: self.jobs.again,
            done: &done,
        };
        // One Whisper server hears one piece after the other.
        let together = voice.model.provider != "local-whisper";
        let end = work.run(&mut lanes, together).await;
        end.map_err(|text| CoreError::Setup { text })
    }

    /// After a recording. Without a voice model the meeting stays as it is, and the person can start it later.
    pub(crate) fn transcribe_alone(self: &Arc<Self>, id: &str) {
        let ready = {
            let db = self.db();
            let own = db.setting("meeting_stt_model").ok().flatten();
            own.is_some_and(|s| !s.is_empty())
                || db.default_model("voice").is_ok_and(|m| m.is_some())
        };
        if ready && let Err(e) = self.start_transcription(id) {
            eprintln!("The transcription did not start: {e}");
        }
    }

    pub(crate) fn start_transcription(self: &Arc<Self>, id: &str) -> Result<Arc<Job>, CoreError> {
        let slot = self.slot(id, MeetingJobKind::Transcribe)?;
        let folder = self.sound_of(id)?;
        let segments = self.db().segments(id).map_err(database)?;
        // A new run takes the old texts away. What would end it at once must not cost the person a transcript.
        if !segments.is_empty() {
            self.voice(id, &slot.job, None)?;
            let tracks = [tracks::MIC, tracks::SYSTEM, tracks::ORIGINAL];
            if !tracks.iter().any(|t| tracks::open(&folder.join(t)).is_ok()) {
                return Err(invalid("The sound of this meeting is not there any more."));
            }
        }
        let old = {
            let mut db = self.db();
            let texts = said(&segments);
            let voices = db.begin_transcript(id).map_err(database)?;
            (texts, voices.ok_or_else(no_meeting)?)
        };
        let (core, job) = (self.clone(), slot.job.clone());
        let work = RT.spawn(async move {
            let end = core.transcribe(&slot, &folder, old).await;
            // After a fault, the file with the last good transcript stays. After a cancel it gets the
            // texts that are there.
            let write = end.is_ok();
            let error = end.unwrap_or_else(|e| Some(e.to_string()));
            let good = error.is_none();
            if let Some(error) = error {
                let _ = core.db().end_transcript(&slot.id, false, Some(&error));
            }
            if write {
                core.write_markdown(&slot.id, &folder);
            }
            // All of it is saved now.
            let cancelled = slot.job.ends_transcription();
            if good && !cancelled {
                core.enhance_alone(slot);
            }
        });
        *job.work.lock().unwrap_or_else(|e| e.into_inner()) = Some(work.abort_handle());
        Ok(job)
    }

    pub(crate) fn start_retry(self: &Arc<Self>, id: &str) -> Result<u32, CoreError> {
        let slot = self.slot(id, MeetingJobKind::Retry)?;
        let folder = self.sound_of(id)?;
        let mut texts = self.db().segments(id).map_err(database)?;
        texts.retain(|s| s.status == "failed");
        if texts.is_empty() {
            return Ok(0);
        }
        let count = texts.len() as u32;
        slot.job.now().total = count;
        let old = self.db().meeting_model(id).map_err(database)?;
        let mut voice = self.voice(id, &slot.job, old)?;
        if let Some(language) = self.db().meeting_language(id).map_err(database)? {
            voice.language = Some(language);
        }
        let (core, job) = (self.clone(), slot.job.clone());
        let work = RT.spawn(async move {
            let id = &*slot.id;
            let of = |wanted| {
                let own = texts.iter().filter(|s| channel(&s.source) == wanted);
                let chunk = own.map(|s| Chunk {
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                    speaker: None,
                    voiced_ms: None,
                    speech_spans: None,
                });
                chunk.collect()
            };
            let end = core.hear(
                &voice,
                &folder,
                (of(Channel::Mic), of(Channel::System)),
                false,
                |done| {
                    core.progress(&slot.job, &done);
                    let _ = core.db().retry_segment(id, &segment(id, done));
                },
            );
            let end = end.await;
            let write = end.is_ok();
            let error = match end {
                Err(e) => Some(e.to_string()),
                Ok(()) => {
                    let left = core.db().segments(id).unwrap_or_default();
                    let left = left.iter().filter(|s| s.status == "failed").count();
                    (left > 0).then(|| format!("{left} chunks failed"))
                }
            };
            if !slot.job.cancelled() {
                let _ = core.db().set_meeting_error(id, error.as_deref());
            }
            if write {
                core.write_markdown(id, &folder);
            }
        });
        *job.work.lock().unwrap_or_else(|e| e.into_inner()) = Some(work.abort_handle());
        Ok(count)
    }

    pub(crate) async fn find_speakers(self: Arc<Self>, id: String) -> Result<bool, CoreError> {
        let slot = self.slot(&id, MeetingJobKind::Speakers)?;
        let folder = self.sound_of(&id)?;
        let state = self.row(&id)?.state;
        if ![MeetingState::Transcribed, MeetingState::Summarized].contains(&state) {
            return Err(invalid("This meeting has no transcript yet."));
        }
        let track = folder.join(tracks::SYSTEM);
        let sound =
            tracks::open(&track).map_err(|_| invalid("The sound of the others is not there."))?;
        let none = || CoreError::Setup {
            text: "This build of Openstyle cannot tell the speakers apart.".into(),
        };
        let diarizer = self.meetings.diarizer.as_ref().ok_or_else(none)?;
        // On a fault or a cancel, the old voices and their names stay.
        let find = async {
            self.wait_for_dictation(&slot.job).await;
            if !diarizer.is_ready().await {
                return Err(none());
            }
            let voices = diarizer.voices(&track, sound.ms()).await;
            voices.ok_or_else(|| failed("the diarizer found no voice"))
        };
        let voices = slot.job.unless_cancelled(find).await;
        let voices = voices.ok_or(CoreError::Cancelled)??;
        if let Err(e) = self.label(&id, &voices, Parts::new(), true) {
            eprintln!("The speakers of a meeting were not saved: {e}");
            return Ok(false);
        }
        self.look_for_persons(&id);
        self.write_markdown(&id, &folder);
        Ok(true)
    }

    /// `None` keeps what is there. `Some(None)` takes the name away, or says that the voice is a person of its own.
    pub(crate) fn change_speaker(
        &self,
        id: &str,
        label: &str,
        name: Option<Option<&str>>,
        into: Option<Option<&str>>,
    ) -> Result<(), CoreError> {
        let changed = self.db().change_speaker(id, label, name, into);
        changed.map_err(database)?;
        self.learn_voice(id, label);
        self.renamed(id)
    }

    /// After a change of a name: the copy next to the sound.
    fn renamed(&self, id: &str) -> Result<(), CoreError> {
        let row = self.db().meeting(id).map_err(database)?;
        let folder = row.and_then(|r| r.audio_dir);
        if let Some(folder) = folder.and_then(|f| self.meetings.own(id, &f)) {
            self.write_markdown(id, &folder);
        }
        Ok(())
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// Starts the transcription, also again. It returns at once: ask `meeting_job` for its progress. A new
    /// run replaces the old transcript, and keeps the names of the voices that are clearly the same.
    pub fn transcribe_meeting(&self, id: String) -> Result<(), CoreError> {
        self.0.start_transcription(&id).map(|_| ())
    }

    /// Tries the pieces again that failed, with the model of that run. Gives their number.
    pub fn retry_failed(&self, id: String) -> Result<u32, CoreError> {
        self.0.start_retry(&id)
    }

    /// Asks the running work to end. The pieces that are done stay. False when there is nothing to cancel.
    pub fn cancel_meeting_job(&self, id: String) -> bool {
        self.0.jobs.cancel(&id)
    }

    /// `None`: nothing works on this meeting.
    pub fn meeting_job(&self, id: String) -> Option<MeetingJob> {
        self.0.jobs.running().get(&id).map(|j| j.shown())
    }

    /// Looks for the voices again. The names of the voices go away, because the numbers are new. False: the
    /// new voices could not be saved, and the old ones stay with their names.
    pub async fn identify_speakers(&self, id: String) -> Result<bool, CoreError> {
        run(self.0.clone().find_speakers(id)).await
    }

    pub fn transcript(&self, id: String) -> Result<Transcript, CoreError> {
        let core = &self.0;
        let row = core.db().meeting(&id).map_err(database)?;
        let row = row.ok_or_else(|| invalid("This meeting is not there any more."))?;
        let folder = row.audio_dir.and_then(|f| core.meetings.own(&id, &f));
        let lines = core
            .merged(&id, folder.as_deref())?
            .into_iter()
            .map(|m| TranscriptLine {
                id: m.segment.id.unwrap_or_default(),
                is_me: m.speaker == Speaker::Me,
                speaker: m.segment.speaker_label,
                name: m.speaker_name,
                start_ms: m.segment.start_ms,
                end_ms: m.segment.end_ms,
                text: m.segment.text,
                enhanced: m.segment.enhanced_text,
            });
        let db = core.db();
        let failed = db.segments(&id).map_err(database)?;
        let speakers = db.speakers(&id).map_err(database)?.into_iter();
        Ok(Transcript {
            lines: lines.collect(),
            speakers: speakers
                .map(|s| MeetingSpeaker {
                    label: s.label,
                    texts: s.texts as u32,
                    quote: s.quote,
                    name: s.name,
                    merged_into: s.merged_into,
                    suggested: s.suggested,
                })
                .collect(),
            failed: failed.iter().filter(|s| s.status == "failed").count() as u32,
            language: db.meeting_language(&id).map_err(database)?,
            lost_names: db.lost_names(&id).map_err(database)?,
        })
    }

    /// `None` takes the name away.
    pub fn name_speaker(
        &self,
        id: String,
        label: String,
        name: Option<String>,
    ) -> Result<(), CoreError> {
        self.0
            .change_speaker(&id, &label, Some(name.as_deref()), None)
    }

    /// This voice is the same person as `into`. `None`: it is not.
    pub fn merge_speaker(
        &self,
        id: String,
        label: String,
        into: Option<String>,
    ) -> Result<(), CoreError> {
        self.0
            .change_speaker(&id, &label, None, Some(into.as_deref()))
    }

    /// For the next run. `None`: it finds the language.
    pub fn set_meeting_language(
        &self,
        id: String,
        language: Option<String>,
    ) -> Result<(), CoreError> {
        let language = language.as_deref().map(str::trim);
        if language.is_some_and(|l| !(2..=8).contains(&l.len())) {
            return Err(invalid("This is not a language."));
        }
        self.0
            .db()
            .set_meeting_language(&id, language)
            .map_err(database)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cloud takes several questions at once, so one can run while the others stand in line.
    #[test]
    fn a_job_waits_only_when_nothing_of_it_runs() {
        let job = Job::new(MeetingJobKind::Enhance);
        let steps = [
            (Place::Line, true, true),
            (Place::Line, true, true),
            (Place::Works, true, false),
            (Place::Line, false, false),
            (Place::Works, false, true),
            (Place::Line, false, false),
        ];
        assert!(!job.shown().waits);
        for (at, (place, on, waits)) in steps.into_iter().enumerate() {
            job.place(place, on);
            assert_eq!(job.shown().waits, waits, "step {at}");
        }
    }
}
