//! The language models of this Mac. More than one can run at once, as long as the memory has room for them
//! (`mlx-llm/pool.ts`).

use crate::{
    data::{DATA, LlmModel},
    http::Error,
    local::{Keep, Local, Programs, Running, State},
};
use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::runtime::Handle;

const GIB: f64 = (1u64 << 30) as f64;

/// A model that runs.
#[derive(Clone, Debug)]
pub struct Member {
    pub id: String,
    /// The most memory that it needs.
    pub peak: u64,
    /// The time of its last use.
    pub used: u64,
    pub busy: bool,
    /// The one of the dictation. It always stays.
    pub pinned: bool,
}

/// Which models have to go, so that this one fits. The ones that nobody used for long go first. With
/// `Err` come the models that are in the way, and how much memory all of them need.
pub fn plan(
    running: &[Member],
    id: &str,
    peak: u64,
    limit: i64,
) -> Result<Vec<String>, (Vec<String>, u64)> {
    if running.iter().any(|m| m.id == id) {
        return Ok(vec![]);
    }
    let mut can_go: Vec<&Member> = running.iter().filter(|m| !m.pinned && !m.busy).collect();
    can_go.sort_by_key(|m| m.used);
    let mut needed = peak + running.iter().map(|m| m.peak).sum::<u64>();
    let fits = |needed: u64| i64::try_from(needed).is_ok_and(|n| n <= limit);
    let mut gone = vec![];
    for member in can_go {
        if fits(needed) {
            break;
        }
        needed -= member.peak;
        gone.push(member.id.clone());
    }
    // Alone it may always try.
    if fits(needed) || gone.len() == running.len() {
        return Ok(gone);
    }
    let stay = running.iter().filter(|m| !gone.contains(&m.id));
    Err((stay.map(|m| m.id.clone()).collect(), needed))
}

/// The memory for language models: what macOS, this app and the speech model leave. It can be below zero.
pub fn budget(ram: u64, speech: bool) -> f64 {
    let ram = ram as f64;
    let system = if ram <= 16.0 * GIB { 3.0 } else { 4.0 };
    let speech = if speech { 2.56 } else { 0.0 };
    ram - system * GIB - 1.65 * GIB - speech * GIB
}

/// The memory of this Mac.
static RAM: LazyLock<u64> = LazyLock::new(|| {
    let mut command = std::process::Command::new("/usr/sbin/sysctl");
    let out = command.args(["-n", "hw.memsize"]).output().ok();
    let text = out.and_then(|o| String::from_utf8(o.stdout).ok());
    // No Mac with this app has less.
    let bytes = text.and_then(|t| t.trim().parse().ok());
    bytes.unwrap_or(8 << 30)
});

pub fn ram() -> u64 {
    *RAM
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

/// See `Pool::reserve`.
pub struct Reserved {
    all: Arc<Mutex<HashMap<String, usize>>>,
    id: String,
}

impl Drop for Reserved {
    fn drop(&mut self) {
        let mut all = lock(&self.all);
        if let Some(count) = all.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                all.remove(&self.id);
            }
        }
    }
}

/// Goes away with a question that nobody waits for any more. Then its model stops.
struct Abandoned(Option<(Local, &'static str, Handle)>);

impl Drop for Abandoned {
    fn drop(&mut self) {
        if let Some((local, id, runtime)) = self.0.take() {
            runtime.spawn(async move { local.stop_abandoned(id).await });
        }
    }
}

struct Entry {
    local: Local,
    used: Instant,
    peak: u64,
    /// A small model of the search. Its work is short, so it never stands in the way of a language model.
    helps: bool,
}

pub struct Pool {
    programs: Programs,
    models: Mutex<HashMap<&'static str, Entry>>,
    /// Written under the lock of `models`.
    ended: AtomicBool,
    /// One start after the other, so that two models do not take the same room.
    start: tokio::sync::Mutex<()>,
    pinned: Mutex<Option<String>>,
    /// The models of the dictations that run now, and how many of them use each one.
    reserved: Arc<Mutex<HashMap<String, usize>>>,
    /// The speech model takes its part of the memory.
    speech: Local,
    /// What the graphics part may use. 0: no model told it yet.
    gpu: AtomicU64,
    born: Instant,
}

/// A model of the catalog, with or without its provider in front.
pub fn find(id: &str) -> Option<&'static LlmModel> {
    let short = id.strip_prefix("local-mlx-llm/").unwrap_or(id);
    DATA.llm_models.iter().find(|m| m.id == short)
}

impl Pool {
    pub fn new(programs: Programs, speech: Local) -> Self {
        Self {
            programs,
            models: Mutex::default(),
            ended: AtomicBool::default(),
            start: tokio::sync::Mutex::default(),
            pinned: Mutex::default(),
            reserved: Arc::default(),
            speech,
            gpu: AtomicU64::default(),
            born: Instant::now(),
        }
    }

    fn models(&self) -> MutexGuard<'_, HashMap<&'static str, Entry>> {
        lock(&self.models)
    }

    /// The model of the dictation, when it has one here.
    pub fn pin(&self, id: Option<&str>) {
        let own = id.and_then(find).map(|m| m.id.clone());
        *lock(&self.pinned) = own;
    }

    /// Until this value goes, no other model takes the place of this one. A dictation keeps it from its start
    /// to its text, also between two requests and when the person chooses another model meanwhile.
    pub fn reserve(&self, id: &str) -> Option<Reserved> {
        let id = find(id)?.id.clone();
        *lock(&self.reserved).entry(id.clone()).or_default() += 1;
        let all = self.reserved.clone();
        Some(Reserved { all, id })
    }

    /// It is on this Mac.
    pub fn has(&self, model: &LlmModel) -> bool {
        self.programs.has_model(&model.hf_id)
    }

    /// The dictation needs this model.
    pub fn stays(&self, id: &str) -> bool {
        lock(&self.reserved).contains_key(id) || lock(&self.pinned).as_deref() == Some(id)
    }

    /// The same for the answer to a question about a meeting. When its caller goes away in the middle, the
    /// model stops: it would write the answer to its end.
    pub async fn long<T>(
        &self,
        model: &'static LlmModel,
        keep: Keep,
        work: impl AsyncFnOnce(u16) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let local = self.local(&model.id, model.peak_bytes, false);
        let mut abandoned = Abandoned(Some((local, &model.id, Handle::current())));
        let result = self.run(model, keep, async |r| r.long(work).await).await;
        abandoned.0 = None;
        result
    }

    fn local(&self, id: &'static str, peak: u64, helps: bool) -> Local {
        let mut models = self.models();
        let entry = models.entry(id).or_insert_with(|| Entry {
            local: Local::default(),
            used: Instant::now(),
            peak,
            helps,
        });
        if self.ended.load(Relaxed) {
            entry.local.refuse();
        }
        entry.used = Instant::now();
        entry.local.clone()
    }

    /// Stops the model when it still writes an answer that nobody waits for.
    pub async fn stop_abandoned(&self, model: &LlmModel) {
        let local = self.models().get(&*model.id).map(|e| e.local.clone());
        if let Some(local) = local {
            local.stop_abandoned(&model.id).await;
        }
    }

    /// Runs `work` with the model and its port.
    pub async fn with<T>(
        &self,
        model: &'static LlmModel,
        keep: Keep,
        work: impl AsyncFnOnce(u16) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.run(model, keep, async |r| work(r.port).await).await
    }

    async fn run<T>(
        &self,
        model: &'static LlmModel,
        keep: Keep,
        work: impl AsyncFnOnce(&mut Running) -> Result<T, Error>,
    ) -> Result<T, Error> {
        // A model that stops at once would start again for each call of one text.
        let keep = keep.map(|k| k.max(Duration::from_secs(5)));
        self.programs.mlx_spec(&[])?; // first the program, then its model
        if !self.programs.has_model(&model.hf_id) {
            return Err(Error::Missing(model.id.clone()));
        }
        let local = self.local(&model.id, model.peak_bytes, false);
        self.within(
            &model.id,
            model.peak_bytes,
            &local,
            keep,
            |port| self.spec(model, port),
            work,
        )
        .await
    }

    /// The same for a small model of the search. It takes only memory that is free, or that an idle model gives
    /// back, and it goes as soon as a language model needs its place.
    pub async fn help<T>(
        &self,
        (id, peak): (&'static str, u64),
        keep: Keep,
        spec: impl Fn(u16) -> Result<openstyle_workers::Spec, Error>,
        work: impl AsyncFnOnce(&mut Running) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let local = self.local(id, peak, true);
        self.within(id, peak, &local, keep, spec, work).await
    }

    async fn within<T>(
        &self,
        id: &'static str,
        peak: u64,
        local: &Local,
        keep: Keep,
        spec: impl Fn(u16) -> Result<openstyle_workers::Spec, Error>,
        work: impl AsyncFnOnce(&mut Running) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if local.state() == State::Stopped {
            let _one = self.start.lock().await;
            if local.state() == State::Stopped {
                while !self.make_room(id, peak).await? {}
                let start = local.with(id, keep, &spec, async |r| Ok(r.gpu));
                if let Some(gpu) = start.await? {
                    self.gpu.store(gpu, Relaxed);
                }
            }
        }
        local.with(id, keep, spec, work).await
    }

    fn spec(&self, model: &LlmModel, port: u16) -> Result<openstyle_workers::Spec, Error> {
        let (port, window) = (port.to_string(), model.context_tokens.to_string());
        let mut spec = self.programs.mlx_spec(&[
            "--llm",
            "--model",
            &model.hf_id,
            "--port",
            &port,
            "--context-tokens",
            &window,
        ])?;
        // A small second model makes it faster, when it is here.
        if let Some(draft) = model
            .draft_hf_id
            .as_ref()
            .filter(|id| self.programs.has_model(id))
        {
            let name = "OPENSTYLE_MLX_LLM_DRAFT_MODEL";
            spec.env.push((name.into(), draft.into()));
        }
        Ok(spec)
    }

    /// False: look again, because something changed.
    async fn make_room(&self, id: &str, peak: u64) -> Result<bool, Error> {
        let all = self
            .models()
            .iter()
            .map(|(id, e)| (*id, e.local.clone(), e.used, (e.peak, e.helps)))
            .collect::<Vec<_>>();
        let running = all
            .iter()
            .filter(|(_, local, ..)| local.state() != State::Stopped);
        let running: Vec<Member> = running
            .map(|(id, local, used, (peak, helps))| Member {
                id: (*id).into(),
                peak: *peak,
                used: match helps {
                    true => 0, // the first one to go
                    false => used.duration_since(self.born).as_millis() as u64,
                },
                // `stop_unless` waits for the end of its short work.
                busy: !helps && local.state() == State::Busy,
                pinned: self.stays(id),
            })
            .collect();
        let mut limit = budget(
            self.programs.ram.unwrap_or_else(ram),
            self.speech.state() != State::Stopped,
        );
        let gpu = self.gpu.load(Relaxed);
        if gpu > 0 {
            limit = limit.min(gpu as f64);
        }
        let gone = plan(&running, id, peak, limit as i64);
        let gone = gone.map_err(|(ways, needed)| {
            Error::NoRoom(format!(
                "Not enough memory to load the local model {}: {:.1} GiB needed, {:.1} GiB budget. These models are in use: {}.",
                id,
                needed as f64 / GIB,
                limit / GIB,
                ways.join(", ")
            ))
        })?;
        for (id, local, ..) in all.iter().filter(|(id, ..)| gone.iter().any(|g| g == id)) {
            // A dictation can have come in the meantime.
            if !local.stop_unless(|| self.stays(id)).await {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// A model starts now.
    pub fn loading(&self) -> bool {
        let models = self.models();
        models.values().any(|e| !e.helps && e.local.loading())
    }

    /// Stops this model. The next use starts it again.
    pub async fn stop_one(&self, id: &str) {
        let local = self.models().get(id).map(|e| e.local.clone());
        if let Some(local) = local {
            local.stop().await;
        }
    }

    /// The app ends: stops all of them, and none starts again.
    pub async fn stop(&self) {
        let all: Vec<Local> = {
            let models = self.models();
            self.ended.store(true, Relaxed);
            models.values().map(|e| e.local.clone()).collect()
        };
        all.iter().for_each(Local::refuse);
        for local in all {
            local.end().await;
        }
    }
}

/// The same pool for the dictation and for the meetings.
pub type Shared = Arc<Pool>;
