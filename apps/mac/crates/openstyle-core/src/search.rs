//! The search in the meetings (`lib/search` of the server): one task keeps the index fresh, and a question
//! finds the nearest places. The hash of the texts is the truth. A hint (`changed`) only makes it faster.

use crate::{Core, OpenstyleCore, RT, database, meetings::run};
use openstyle_db::index::{Find, IndexState, MOST_MEETINGS, NewPiece, Piece};
use openstyle_meetings::tracks::now_ms;
use openstyle_model::*;
use openstyle_providers::{
    data::{DATA, FindModel},
    finder::{self, BATCH, Kind, MOST_ANSWERS},
    http::Error,
};
use openstyle_search::{
    chunks::{self, Chunk, Segment, utf16},
    query,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

pub const MODEL: &str = "search_embedding_model";
/// After the first, the second and the third failure. Then only after a change of the text.
const AGAIN: [i64; 3] = [60_000, 5 * 60_000, 30 * 60_000];
/// Pieces of a meeting that stand for it in a question.
const OF_MEETING: usize = 8;
/// Meetings that the question to `vec0` itself leaves out. More of them go away after it.
const LEFT_OUT: usize = 5;
/// About how many pieces a meeting has.
const PIECES: usize = 46;
/// What each of the two lists gives to the fusion.
const EACH: usize = 50;
/// UTF-16 units of a text for the second model, and of a text for the person.
const ANSWER: usize = 3_000;
pub(crate) const SHOWN: usize = 400;
const MOST: usize = 50;

pub struct Search {
    hints: Mutex<Vec<String>>,
    wake: Arc<tokio::sync::Notify>,
    /// How long it waits for the end of other work, and between two looks at all meetings.
    gate: Duration,
    round: Duration,
}

impl Search {
    /// `quick`: in a test nobody waits so long.
    pub fn new(quick: bool) -> Self {
        let (gate, round) = if quick { (20, 4_000) } else { (2_000, 300_000) };
        Self {
            hints: Mutex::default(),
            wake: Default::default(),
            gate: Duration::from_millis(gate),
            round: Duration::from_millis(round),
        }
    }

    fn hints(&self) -> MutexGuard<'_, Vec<String>> {
        self.hints.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The texts of this meeting are others now, or it is gone.
    pub fn changed(&self, meeting: &str) {
        let mut hints = self.hints();
        if !hints.iter().any(|h| h == meeting) {
            hints.push(meeting.into());
        }
        self.wake.notify_one();
    }
}

/// What a question looks at.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub within: Within,
    /// One of these tags.
    pub tags: Vec<String>,
    /// From the first time to just before the second one.
    pub time: Option<(i64, i64)>,
    pub not: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub enum Within {
    #[default]
    All,
    NoFolder,
    /// With the folders in it.
    Folder(String),
    /// Without the folders in it.
    OnlyFolder(String),
    Meeting(String),
}

#[derive(Clone, Copy, Debug)]
pub enum Ask<'a> {
    Text(&'a str),
    /// What is like this meeting.
    Like(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Only what is near in its meaning.
    Near,
    /// Also the words. Then the second model sorts so many of the first ones, when it is there.
    NearAndWords { answers: usize },
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub piece: Piece,
    pub score: f64,
    /// Of the second model.
    pub answers: Option<f64>,
}

/// The texts of a meeting as the index sees them.
struct Source {
    chunks: Vec<(chunks::Kind, Chunk)>,
    hash: String,
    folder: String,
}

/// The title and the tags in one text.
fn about(title: Option<&str>, tags: &[String]) -> Option<String> {
    let title = title
        .map(openstyle_providers::js::trim)
        .filter(|t| !t.is_empty());
    let tags = (!tags.is_empty()).then(|| format!("Tags: {}", tags.join(", ")));
    let lines: Vec<String> = title.map(Into::into).into_iter().chain(tags).collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn current(state: Option<&IndexState>, model: &str, hash: &str) -> bool {
    state.is_some_and(|s| s.error.is_none() && s.model == model && s.source_hash == hash)
}

/// A meeting that failed can have another try now.
fn due(state: &IndexState) -> bool {
    let wait = AGAIN.get((state.attempts - 1).max(0) as usize);
    wait.is_some_and(|wait| now_ms() >= state.at + wait)
}

/// At most `most` of them, with the same distance between them, and always the first and the last one.
fn spread<T: Clone>(all: &[T], most: usize) -> Vec<T> {
    match all.len() {
        n if n <= most => all.to_vec(),
        n => (0..most)
            .map(|i| all[(i as f64 * (n - 1) as f64 / (most - 1) as f64).round() as usize].clone())
            .collect(),
    }
}

/// What became of one meeting.
#[derive(Debug, PartialEq, Eq)]
enum Done {
    Ready,
    /// Something else came first. Later again.
    Later,
}

impl Core {
    /// The model that the person chose, when it is on this Mac.
    pub(crate) fn search_model(&self) -> Option<&'static FindModel> {
        let id = self.db().setting(MODEL).ok().flatten()?;
        finder::model(&id).filter(|m| self.finder.has(m))
    }

    fn source(&self, id: &str, model: &str) -> Result<Option<Source>, CoreError> {
        let db = self.db();
        let Some(row) = db.meeting(id).map_err(database)? else {
            return Ok(None);
        };
        let summary = db.summary_texts(id).map_err(database)?.1;
        drop(db);
        let folder = row.audio_dir.as_deref().map(std::path::Path::new);
        let merged = self.merged(id, folder)?.into_iter();
        let segments: Vec<Segment> = merged
            .filter_map(|m| {
                let text = m.segment.enhanced_text.unwrap_or(m.segment.text);
                let id = m.segment.id.filter(|id| !id.is_empty())?;
                let text = utf16(&text);
                (!chunks::trim(&text).is_empty()).then_some(Segment {
                    id,
                    text,
                    start_ms: Some(m.segment.start_ms),
                    end_ms: Some(m.segment.end_ms),
                })
            })
            .collect();
        let about = about(row.title.as_deref(), &row.tags);
        let summary = summary.filter(|s| !openstyle_providers::js::trim(s).is_empty());

        let mut json = format!("[{},", chunks::VERSION);
        chunks::json_text(&utf16(model), &mut json);
        json += ",[";
        for (i, s) in segments.iter().enumerate() {
            json += if i == 0 { "[" } else { ",[" };
            chunks::json_text(&utf16(&s.id), &mut json);
            json.push(',');
            chunks::json_text(&s.text, &mut json);
            json.push(']');
        }
        json.push(']');
        for text in [&about, &summary] {
            json.push(',');
            match text {
                Some(text) => chunks::json_text(&utf16(text), &mut json),
                None => json += "null",
            }
        }
        json.push(']');

        let language = row.language.as_deref();
        let of = |kind, segments: &[Segment]| {
            let all = chunks::chunks(segments, language, kind).into_iter();
            all.map(move |c| (kind, c)).collect::<Vec<_>>()
        };
        let one = |text: &str| {
            [Segment {
                id: "summary".into(),
                text: utf16(text),
                start_ms: None,
                end_ms: None,
            }]
        };
        let mut all = of(chunks::Kind::Transcript, &segments);
        if let Some(about) = &about {
            let text = utf16(about);
            all.push((
                chunks::Kind::Meta,
                Chunk {
                    segments: vec![],
                    start: 0,
                    end: None,
                    start_ms: None,
                    end_ms: None,
                    tokens: chunks::tokens(&text),
                    hash: chunks::text_hash(&text, chunks::Kind::Meta),
                    text,
                },
            ));
        }
        if let Some(summary) = &summary {
            let parts = of(chunks::Kind::Summary, &one(summary)).into_iter();
            all.extend(parts.map(|(kind, c)| {
                (
                    kind,
                    Chunk {
                        segments: vec![],
                        ..c
                    },
                )
            }));
        }
        Ok(Some(Source {
            chunks: all,
            hash: chunks::sha256(&json),
            folder: row.folder.unwrap_or_default(),
        }))
    }

    /// Waits until nobody dictates. False: a job came, and it has the first place.
    async fn index_may_go_on(&self, meeting: &str) -> bool {
        while self.dictates() {
            tokio::time::sleep(self.search.gate).await;
        }
        self.jobs.is_free(meeting)
    }

    /// Only a piece with a new text goes to the model. All rows of the meeting change at once.
    async fn index(&self, id: &str, model: &'static FindModel) -> Result<Done, (String, Error)> {
        let inner = |e: CoreError| (String::new(), Error::Worker(e.to_string()));
        if !self.jobs.is_free(id) {
            return Ok(Done::Later);
        }
        let Some(source) = self.source(id, &model.id).map_err(inner)? else {
            return self
                .db()
                .clean_index()
                .map(|()| Done::Ready)
                .map_err(|e| inner(database(e)));
        };
        let (state, known, words) = {
            let db = self.db();
            let read = || {
                Ok((
                    db.index_state(id)?,
                    db.piece_hashes(id, &model.id)?,
                    db.has_all_words(id)?,
                ))
            };
            read().map_err(|e| inner(database(e)))?
        };
        if current(state.as_ref(), &model.id, &source.hash) && words {
            if state.is_some_and(|s| s.folder != source.folder) {
                self.db()
                    .follow_folder(id)
                    .map_err(|e| inner(database(e)))?;
            }
            return Ok(Done::Ready);
        }
        let mut free: HashMap<String, VecDeque<i64>> = HashMap::new();
        for (row, hash) in known {
            free.entry(hash).or_default().push_back(row);
        }
        let kept: Vec<Option<i64>> = source
            .chunks
            .iter()
            .map(|(_, c)| free.get_mut(&c.hash)?.pop_front())
            .collect();
        let text = |c: &Chunk| String::from_utf16_lossy(&c.text);
        let new = source.chunks.iter().zip(&kept).filter(|(_, k)| k.is_none());
        let new: Vec<String> = new.map(|((_, c), _)| text(c)).collect();
        let mut vectors = VecDeque::new();
        for part in new.chunks(BATCH) {
            if !self.index_may_go_on(id).await
                || self.search_model().map(|m| &m.id) != Some(&model.id)
            {
                return Ok(Done::Later);
            }
            let found = self.finder.embed(model, Kind::Document, part).await;
            for vector in found.map_err(|e| (source.hash.clone(), e))? {
                vectors.push_back(query::small(&vector).expect("the finder refuses other numbers"));
            }
        }
        let pieces = source
            .chunks
            .iter()
            .zip(kept)
            .map(|((kind, c), id)| NewPiece {
                id,
                kind: match kind {
                    chunks::Kind::Transcript => "transcript",
                    chunks::Kind::Meta => "meta",
                    chunks::Kind::Summary => "summary",
                },
                segments: serde_json::to_string(&c.segments).expect("plain texts"),
                start: c.start as i64,
                end: c.end.map(|e| e as i64),
                start_ms: c.start_ms,
                end_ms: c.end_ms,
                tokens: c.tokens as i64,
                hash: c.hash.clone(),
                text: text(c),
                vector: match id {
                    Some(_) => vec![],
                    None => vectors.pop_front().expect("one for each new piece"),
                },
            });
        let pieces: Vec<NewPiece> = pieces.collect();
        // All texts can be known already, so this is not always after a wait.
        if !self.index_may_go_on(id).await || self.meetings.works().stopped() {
            return Ok(Done::Later);
        }
        // A change in the meantime: nothing old goes into the index.
        let same = self
            .source(id, &model.id)
            .map_err(inner)?
            .is_some_and(|s| s.hash == source.hash);
        if !same || !self.jobs.is_free(id) || self.search_model().map(|m| &m.id) != Some(&model.id)
        {
            return Ok(Done::Later);
        }
        let written = self
            .db()
            .write_index(id, &model.id, &source.hash, now_ms(), &pieces);
        written
            .map(|()| Done::Ready)
            .map_err(|e| inner(database(e)))
    }

    /// The meetings that need work, the newest first. `all`: also those that only a look at their texts
    /// can find.
    fn to_index(&self, model: &str, all: bool) -> Vec<String> {
        let rows = self.db().to_index().unwrap_or_default().into_iter();
        // After the last try, only another text helps. Something outside of this app can have changed it.
        let is_new = |id: &str, old: &str| {
            let source = self.source(id, model).ok().flatten();
            source.is_some_and(|s| s.hash != old)
        };
        let needs = |id: &str, folder: &str, state: Option<&IndexState>| match state {
            None => true,
            Some(s) if s.model != model => true,
            Some(s) if s.error.is_some() => due(s) || all && is_new(id, &s.source_hash),
            Some(s) => all || s.folder != folder,
        };
        let rows = rows.filter(|(id, folder, state)| needs(id, folder, state.as_ref()));
        rows.map(|(id, ..)| id).collect()
    }

    /// From the start of the app to its end.
    pub(crate) fn keep_index(self: &Arc<Self>) {
        let core = Arc::downgrade(self);
        RT.spawn(async move {
            let mut queue = VecDeque::<String>::new();
            let (mut seen, mut looked) = (None, tokio::time::Instant::now());
            loop {
                let Some(core) = core.upgrade() else { return };
                let Ok(hold) = core.meetings.hold() else {
                    return;
                };
                let (gate, round) = (core.search.gate, core.search.round);
                let wait = match core.search_model() {
                    None => {
                        (seen, queue) = (None, VecDeque::new());
                        gate * 3
                    }
                    Some(model) => {
                        if seen != Some(&model.id) || looked.elapsed() >= round {
                            let _ = core.db().clean_index();
                            let all = seen == Some(&model.id);
                            let more = core.to_index(&model.id, all);
                            (seen, looked) = (Some(&model.id), tokio::time::Instant::now());
                            queue.extend(more);
                        }
                        for id in std::mem::take(&mut *core.search.hints()).into_iter().rev() {
                            queue.retain(|q| *q != id);
                            queue.push_front(id);
                        }
                        if queue.is_empty() {
                            round.saturating_sub(looked.elapsed())
                        } else if !core.jobs.rest() || core.dictates() {
                            gate
                        } else {
                            let id = queue.pop_front().expect("not empty");
                            // The end of the app stops the work, and the meeting comes again at the next start.
                            match core.meetings.unless_stopped(core.index(&id, model)).await {
                                None => return,
                                Some(Ok(Done::Ready)) => Duration::ZERO,
                                Some(Ok(Done::Later)) => {
                                    queue.push_back(id);
                                    gate
                                }
                                // Other models need the memory now: that is no fault of the meeting.
                                Some(Err((_, Error::NoRoom(_)))) => {
                                    queue.push_back(id);
                                    gate * 5
                                }
                                // The model went away in the middle: that is none either.
                                Some(Err(_)) if core.search_model().is_none() => gate,
                                Some(Err((hash, e))) => {
                                    let kind = match e {
                                        Error::Answer(_) => "embed_bad_response",
                                        _ => "worker_unavailable",
                                    };
                                    eprintln!("A meeting did not come into the search: {kind}");
                                    let db = core.db();
                                    let _ = db.fail_index(&id, &model.id, &hash, now_ms(), kind);
                                    Duration::ZERO
                                }
                            }
                        }
                    }
                };
                drop(hold);
                if wait.is_zero() {
                    tokio::task::yield_now().await;
                    continue;
                }
                // Only these two, so that the core can go away while this waits.
                let (wake, stop) = (core.search.wake.clone(), core.meetings.works());
                drop(core);
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = wake.notified() => {}
                    () = stop.stops() => return,
                }
            }
        });
    }

    /// The vectors of a question.
    async fn vectors(
        &self,
        ask: Ask<'_>,
        model: &'static FindModel,
    ) -> Result<Vec<Vec<i8>>, CoreError> {
        let small = |all: Vec<Vec<f32>>| all.iter().filter_map(|v| query::small(v)).collect();
        let id = match ask {
            Ask::Text(text) => {
                let found = self.finder.embed(model, Kind::Query, &[text.into()]).await;
                return found.map(small).map_err(fault);
            }
            Ask::Like(id) => id,
        };
        let Some(source) = self.source(id, &model.id)? else {
            return Ok(vec![]);
        };
        {
            let db = self.db();
            if current(
                db.index_state(id).map_err(database)?.as_ref(),
                &model.id,
                &source.hash,
            ) {
                let rows = db.piece_hashes(id, &model.id).map_err(database)?;
                let rows = spread(&rows, OF_MEETING).into_iter();
                let all: Result<Vec<_>, _> = rows.map(|(row, _)| db.vector(row)).collect();
                return Ok(all.map_err(database)?.into_iter().flatten().collect());
            }
        }
        // It is not in the index yet. These vectors are not stored.
        let texts = spread(&source.chunks, OF_MEETING).into_iter();
        let texts: Vec<String> = texts
            .map(|(_, c)| String::from_utf16_lossy(&c.text))
            .collect();
        let found = self.finder.embed(model, Kind::Document, &texts).await;
        found.map(small).map_err(fault)
    }

    /// The best places first.
    pub(crate) async fn find(
        &self,
        ask: Ask<'_>,
        scope: &Scope,
        way: Way,
        most: usize,
    ) -> Result<Vec<Hit>, CoreError> {
        if self.meetings.works().stopped() {
            return Err(CoreError::Cancelled);
        }
        let model = self.search_model().ok_or_else(off)?;
        let most = most.clamp(1, MOST);
        let folders = match &scope.within {
            Within::NoFolder => Some(vec![String::new()]),
            Within::Folder(id) => match self.db().folder_with_inner(id).map_err(database)? {
                Some(all) => Some(all),
                None => return Ok(vec![]),
            },
            Within::OnlyFolder(id) => Some(vec![id.clone()]),
            Within::All | Within::Meeting(_) => None,
        };
        let mut only = match &scope.within {
            Within::Meeting(id) => Some(vec![id.clone()]),
            _ => None,
        };
        if !scope.tags.is_empty() || scope.time.is_some() {
            let some = self
                .db()
                .meetings_with(&scope.tags, scope.time)
                .map_err(database)?;
            only = Some(match only {
                Some(own) => own.into_iter().filter(|id| some.contains(id)).collect(),
                None => some,
            });
        }
        if only.as_ref().is_some_and(Vec::is_empty) {
            return Ok(vec![]);
        }
        let (words, answers) = match (way, ask) {
            (Way::NearAndWords { answers }, Ask::Text(text)) => (Some(text), answers),
            _ => (None, 0),
        };
        let mut seen = HashSet::new();
        let not: Vec<String> = scope
            .not
            .iter()
            .filter(|id| seen.insert(*id))
            .cloned()
            .collect();
        let in_question = if not.len() <= LEFT_OUT { &not[..] } else { &[] };
        let count = if words.is_some() {
            most.max(EACH)
        } else {
            most
        };
        let count = if in_question.len() == not.len() {
            count
        } else {
            count + PIECES * not.len()
        };
        let vectors = self.vectors(ask, model).await?;

        let mut hits: Vec<Hit> = vec![];
        let mut fused = vec![];
        {
            let db = self.db();
            let mut best: HashMap<i64, f64> = HashMap::new();
            let groups: Vec<Option<&[String]>> = match &only {
                Some(only) => only.chunks(MOST_MEETINGS).map(Some).collect(),
                None => vec![None],
            };
            let places: Vec<Option<&str>> = match &folders {
                Some(all) => all.iter().map(|f| Some(&**f)).collect(),
                None => vec![None],
            };
            for vector in &vectors {
                for only in &groups {
                    for place in &places {
                        let find = Find {
                            model: &model.id,
                            count: count.min(4096),
                            only: *only,
                            not: in_question,
                        };
                        for (id, _, distance) in
                            db.nearest(vector, *place, &find).map_err(database)?
                        {
                            let score = best.entry(id).or_insert(f64::MIN);
                            *score = score.max(1.0 - distance);
                        }
                    }
                }
            }
            let inside = |p: &Piece| {
                !not.contains(&p.meeting) && folders.as_ref().is_none_or(|f| f.contains(&p.folder))
            };
            for (id, score) in best {
                // A row can be gone, and a meeting can have moved since its vectors were written.
                if let Some(piece) = db
                    .piece(id, &model.id)
                    .map_err(database)?
                    .filter(|p| inside(p))
                {
                    hits.push(Hit {
                        piece,
                        score,
                        answers: None,
                    });
                }
            }
            hits.sort_by(|a, b| {
                b.score
                    .total_cmp(&a.score)
                    .then(a.piece.id.cmp(&b.piece.id))
            });
            if let Some(text) = words {
                let find = Find {
                    model: &model.id,
                    count: EACH,
                    only: only.as_deref(),
                    not: &not,
                };
                let found = db
                    .with_words(&query::fts(text), folders.as_deref(), &find)
                    .map_err(database)?;
                let near: Vec<i64> = hits.iter().take(EACH).map(|h| h.piece.id).collect();
                let with: Vec<i64> = found.iter().map(|p| p.id).collect();
                fused = query::fuse(&[&near, &with]);
                for piece in found {
                    if hits.iter().all(|h| h.piece.id != piece.id) {
                        let stored = db.vector(piece.id).map_err(database)?;
                        let score = stored
                            .zip(vectors.first())
                            .map_or(0.0, |(s, q)| query::cosine(q, &s));
                        hits.push(Hit {
                            piece,
                            score,
                            answers: None,
                        });
                    }
                }
            }
        }
        let Some(text) = words else {
            hits.truncate(most);
            return Ok(hits);
        };
        let mut by_id: HashMap<i64, Hit> = hits.into_iter().map(|h| (h.piece.id, h)).collect();
        let mut hits: Vec<Hit> = fused.iter().filter_map(|id| by_id.remove(id)).collect();
        if answers > 0 && !hits.is_empty() && self.finder.can_rerank() {
            let first = answers.min(MOST_ANSWERS).min(hits.len());
            let texts: Result<Vec<String>, _> = hits[..first]
                .iter()
                .map(|h| self.text_of(&h.piece, ANSWER))
                .collect();
            // Without an answer, the order stays as it is.
            if let Ok(scores) = self.finder.rerank(text, &texts?).await {
                for (hit, score) in hits.iter_mut().zip(scores) {
                    hit.answers = Some(score);
                }
                // A stable sort: two equal ones stay in their order.
                hits[..first].sort_by(|a, b| {
                    b.answers
                        .unwrap_or(0.0)
                        .total_cmp(&a.answers.unwrap_or(0.0))
                });
            }
        }
        hits.truncate(most);
        Ok(hits)
    }

    /// The text there as it is now, at most `most` UTF-16 units.
    pub(crate) fn text_of(&self, piece: &Piece, most: usize) -> Result<String, CoreError> {
        let db = self.db();
        let (mut start, mut end) = (piece.start as usize, piece.end.map(|e| e as usize));
        let texts: Vec<String> = match &*piece.kind {
            "meta" => {
                (start, end) = (0, None);
                let row = db.meeting(&piece.meeting).map_err(database)?;
                row.and_then(|r| about(r.title.as_deref(), &r.tags))
                    .into_iter()
                    .collect()
            }
            "summary" => db
                .summary_texts(&piece.meeting)
                .map_err(database)?
                .1
                .into_iter()
                .collect(),
            _ => {
                let ids: Vec<String> = serde_json::from_str(&piece.segments).unwrap_or_default();
                let texts = ids
                    .iter()
                    .map(|id| Ok(db.segment_text(&piece.meeting, id)?.unwrap_or_default()));
                texts.collect::<Result<_, _>>().map_err(database)?
            }
        };
        let texts: Vec<Vec<u16>> = texts.iter().map(|t| utf16(t)).collect();
        let texts: Vec<&[u16]> = texts.iter().map(|t| &**t).collect();
        let mut text = chunks::span(&texts, start, end);
        if text.len() > most {
            text.truncate(most - 1);
            text.extend("…".encode_utf16());
        }
        Ok(String::from_utf16_lossy(&text))
    }
}

fn fault(error: Error) -> CoreError {
    match error {
        Error::Missing(_) => off(),
        Error::Setup(text) => CoreError::Setup { text },
        Error::NoRoom(_) => CoreError::Setup {
            text: "Other models use the memory of this Mac now. Try it again in a few minutes."
                .into(),
        },
        _ => CoreError::Helper {
            text: "The model of the search did not answer. Try it again.".into(),
        },
    }
}

fn off() -> CoreError {
    CoreError::Setup {
        text: "Choose a model for the search in Models.".into(),
    }
}

impl OpenstyleCore {
    /// The end of the app stops this work, and waits for it.
    async fn until_the_end<T: Send + 'static>(
        &self,
        hold: openstyle_meetings::works::Hold,
        work: impl Future<Output = Result<T, CoreError>> + Send + 'static,
    ) -> Result<T, CoreError> {
        let core = self.0.clone();
        let work = async move {
            let _hold = hold;
            core.meetings.unless_stopped(work).await
        };
        run(work).await.unwrap_or(Err(CoreError::Cancelled))
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// The best places first, by their meaning and not only by their words. Only inside `within`, and with
    /// one of the tags when there are some.
    pub async fn search_meetings(
        &self,
        question: String,
        within: MeetingsIn,
        tags: Vec<String>,
        most: u32,
    ) -> Result<Vec<SearchHit>, CoreError> {
        let core = self.0.clone();
        let hold = core.meetings.hold()?;
        let search = async move {
            let scope = Scope {
                within: match within {
                    MeetingsIn::All => Within::All,
                    MeetingsIn::NoFolder => Within::NoFolder,
                    MeetingsIn::Folder { id } => Within::Folder(id),
                },
                tags,
                ..Scope::default()
            };
            let question = openstyle_providers::js::trim(&question);
            if question.is_empty() {
                return Ok(vec![]);
            }
            let hits = core
                .find(Ask::Text(question), &scope, Way::Near, most as usize)
                .await?;
            let hit = |h: Hit| {
                let row = core.db().meeting(&h.piece.meeting).map_err(database)?;
                Ok(SearchHit {
                    id: h.piece.id,
                    title: row.as_ref().and_then(|r| r.title.clone()),
                    started_at: row.as_ref().and_then(|r| r.started_at),
                    folder: row.and_then(|r| r.folder),
                    place: match (&*h.piece.kind, h.piece.start_ms, h.piece.end_ms) {
                        ("transcript", Some(start_ms), Some(end_ms)) => {
                            SearchPlace::Transcript { start_ms, end_ms }
                        }
                        ("summary", ..) => SearchPlace::Summary,
                        _ => SearchPlace::Title,
                    },
                    text: core.text_of(&h.piece, SHOWN)?,
                    score: h.score,
                    segments: serde_json::from_str(&h.piece.segments).unwrap_or_default(),
                    meeting: h.piece.meeting,
                })
            };
            hits.into_iter().map(hit).collect()
        };
        self.until_the_end(hold, search).await
    }

    /// The words of a question that say something, for example to mark them in a text.
    pub fn search_words(&self, question: String) -> Vec<String> {
        query::words(&question)
    }

    pub fn search_status(&self) -> Result<SearchStatus, CoreError> {
        let model = self.0.search_model();
        let rows = self.0.db().to_index().map_err(database)?;
        let ready = |folder: &String, state: &Option<IndexState>| {
            let own = state
                .as_ref()
                .filter(|s| s.error.is_none() && s.folder == *folder);
            own.is_some_and(|s| model.is_some_and(|m| m.id == s.model))
        };
        let ready = rows
            .iter()
            .filter(|(_, folder, state)| ready(folder, state));
        let failed = |s: &IndexState| s.error.is_some() && model.is_some_and(|m| m.id == s.model);
        let failed = rows.iter().filter(|(.., s)| s.as_ref().is_some_and(failed));
        Ok(SearchStatus {
            model: model.map(|m| m.id.clone()),
            ready: ready.count() as u32,
            meetings: rows.len() as u32,
            failed: failed.count() as u32,
        })
    }

    /// The person chooses this model of the search, or none. It loads once, so that a fault shows now.
    pub async fn use_search_model(&self, id: Option<String>) -> Result<(), CoreError> {
        let hold = self.0.meetings.hold()?;
        let Some(id) = id else {
            self.0.db().set_setting(MODEL, None).map_err(database)?;
            self.0.finder.stop_embed().await;
            return Ok(());
        };
        let known = finder::model(&id).filter(|m| self.0.finder.has(m));
        let model = known.ok_or_else(|| CoreError::Setup {
            text: "The model of the search is not on this Mac yet.".into(),
        })?;
        let core = self.0.clone();
        let warm = async move { core.finder.warm(model).await.map_err(fault) };
        self.until_the_end(hold, warm).await?;
        self.0
            .db()
            .set_setting(MODEL, Some(&model.id))
            .map_err(database)?;
        self.0.search.wake.notify_one();
        Ok(())
    }

    /// The models of the search, with the state of their downloads. `download_model` takes their choice.
    pub fn search_models(&self) -> Vec<SearchModel> {
        let own = self.0.db().setting(MODEL).ok().flatten();
        let all = DATA.embed_models.iter().map(|m| SearchModel {
            id: m.id.clone(),
            name: m.card.name.clone(),
            size_bytes: m.card.size,
            chosen: own.as_deref() == Some(&m.id),
            state: crate::setup::model_state(&self.0.models, "local-mlx-embed", &m.id),
        });
        all.collect()
    }
}

impl OpenstyleCore {
    /// For the eval tool: each way to ask, and not only that of the page. Gives each place with its text.
    pub async fn find_places(
        &self,
        ask: Ask<'_>,
        scope: &Scope,
        way: Way,
        most: usize,
    ) -> Result<Vec<(Hit, String)>, CoreError> {
        let hits = self.0.find(ask, scope, way, most).await?.into_iter();
        hits.map(|h| Ok((h.clone(), self.0.text_of(&h.piece, SHOWN)?)))
            .collect()
    }
}
