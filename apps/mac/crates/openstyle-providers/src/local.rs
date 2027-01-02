//! One local model in its own process: started when it is needed, kept for a while, then stopped.

use crate::http::Error;
use crate::worker::Managed;
use openstyle_workers::{Event, Ready, Spec, Worker};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::{Mutex, mpsc::UnboundedReceiver},
};

/// The programs of the app. `None`: this build does not have it.
#[derive(Clone, Debug, Default)]
pub struct Programs {
    /// The MLX worker, for speech and for the cleanup, in a fixed place.
    pub mlx: Option<PathBuf>,
    /// The one that the app downloads, when there is none in a fixed place.
    pub worker: Option<Managed>,
    pub whisper: Option<PathBuf>,
    pub whisper_models: Option<PathBuf>,
    /// `coreml-asr`, and the folder with one folder for each of its models.
    pub coreml: Option<PathBuf>,
    pub coreml_models: Option<PathBuf>,
    /// The Hugging Face folder with the models. `None`: the one of the environment.
    pub models: Option<PathBuf>,
    /// Only for tests: an address in the place of Hugging Face.
    pub hub: Option<String>,
    /// Nothing may be downloaded.
    pub offline: bool,
    /// Only for tests: the memory of the Mac, in bytes.
    pub ram: Option<u64>,
}

/// `HF_HUB_OFFLINE`, as the Hugging Face tools read it.
pub fn is_offline(value: Option<&str>) -> bool {
    let value = value.unwrap_or_default().to_uppercase();
    ["1", "ON", "YES", "TRUE"].contains(&&*value)
}

/// The folder of the models. First the one of the app, then the environment in the order of the Hugging
/// Face tools.
fn hub_in(home: Option<&Path>, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |name| var(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    match home {
        Some(home) => Some(home.join("hub")),
        None => var("HF_HUB_CACHE")
            .or_else(|| var("HUGGINGFACE_HUB_CACHE"))
            .or_else(|| var("HF_HOME").map(|h| h.join("hub")))
            .or_else(|| var("HOME").map(|h| h.join(".cache/huggingface/hub"))),
    }
}

impl Programs {
    pub fn hub_folder(&self) -> Option<PathBuf> {
        hub_in(self.models.as_deref(), |name| std::env::var_os(name))
    }

    /// True when all files of the model are in the Hugging Face folder.
    pub fn has_model(&self, hf_id: &str) -> bool {
        self.has_version(hf_id, None)
    }

    /// The same for one commit. `None`: any.
    pub fn has_version(&self, hf_id: &str, revision: Option<&str>) -> bool {
        let name = format!("models--{}", hf_id.replace('/', "--"));
        self.hub_folder()
            .is_some_and(|h| crate::models::complete(&h.join(name), revision))
    }

    /// No test waits for a real pause.
    pub(crate) fn wait(&self, wait: Duration) -> Duration {
        match self.hub {
            Some(_) => wait / 100,
            None => wait,
        }
    }

    /// The language model for this Mac, by its memory (`recommendedMlxLlmId`).
    pub fn recommended_llm(&self) -> &'static str {
        match self.ram.unwrap_or_else(crate::pool::ram) >= 16 << 30 {
            true => "sensenova-loop-9b-4bit",
            false => "gemma-4-e2b-qat-4bit",
        }
    }

    /// This build can run MLX models, now or after a download.
    pub fn runs_mlx(&self) -> bool {
        self.mlx.is_some() || self.worker.is_some()
    }

    /// Nothing is left to download for it.
    pub fn has_mlx(&self) -> bool {
        self.mlx.is_some() || self.worker.as_ref().is_some_and(Managed::there)
    }

    /// The MLX worker never downloads by itself: a missing model is an error, and not some
    /// gigabytes that nobody asked for.
    pub fn mlx_spec(&self, args: &[&str]) -> Result<Spec, Error> {
        let program = match (&self.mlx, &self.worker) {
            (Some(program), _) => program.clone(),
            (None, Some(worker)) if worker.there() => worker.program(),
            (None, Some(_)) => {
                let text = "The program for the models of this Mac is not complete. Download the model again in Models.";
                return Err(Error::Setup(text.into()));
            }
            (None, None) => return Err(Error::Setup("This build has no MLX worker.".into())),
        };
        let mut spec = Spec::new(program, Ready::Json);
        spec.args = args.iter().map(Into::into).collect();
        spec.env = vec![
            ("PYTHONUNBUFFERED".into(), "1".into()),
            ("HF_HUB_OFFLINE".into(), "1".into()),
        ];
        // The same folder as the downloads, whatever the environment says.
        if let Some(hub) = self.hub_folder() {
            for name in ["HF_HUB_CACHE", "HUGGINGFACE_HUB_CACHE"] {
                spec.env.push((name.into(), hub.clone().into()));
            }
        }
        if let Some(models) = &self.models {
            spec.env.push(("HF_HOME".into(), models.into()));
        }
        Ok(spec)
    }
}

pub struct Running {
    model: String,
    worker: Worker,
    events: UnboundedReceiver<Event>,
    pub port: u16,
    /// What the graphics part may use, when the worker tells it.
    pub gpu: Option<u64>,
    /// For a worker that loads its model after the start.
    pub loaded: bool,
    next: u64,
    /// A request whose caller went away before the answer.
    open: Option<u64>,
    /// The same for a long answer over HTTP. The worker would go on with it for a minute.
    long: bool,
}

impl Running {
    async fn start(model: &str, port: u16, mut spec: Spec) -> Result<Self, Error> {
        spec.restarts = 0; // the next dictation starts it again
        let (worker, mut events) = Worker::start(spec)
            .await
            .map_err(|e| Error::Worker(e.to_string()))?;
        // The worker tells its port in the ready line.
        let (mut port, mut gpu) = (port, None);
        while let Ok(event) = events.try_recv() {
            if let Event::Ready {
                line: Some(line), ..
            } = event
            {
                port = line["port"].as_u64().map_or(port, |own| own as u16);
                gpu = line["metal"]["max_recommended_working_set_size"].as_u64();
            }
        }
        Ok(Self {
            model: model.into(),
            worker,
            events,
            port,
            gpu,
            loaded: false,
            next: 1,
            open: None,
            long: false,
        })
    }

    /// Reads away what the worker said since the last use. False when it stopped.
    fn lives(&mut self) -> bool {
        while let Ok(event) = self.events.try_recv() {
            if matches!(event, Event::Exited { .. }) {
                return false;
            }
        }
        !self.events.is_closed()
    }

    /// Waits a moment for the end of an abandoned request: the worker does one after the other.
    /// False when it is still busy. Then a new worker is faster.
    async fn settles(&mut self) -> bool {
        let Some(open) = self.open else { return true };
        let end = async {
            while let Some(event) = self.events.recv().await {
                if let Event::Output(line) = event
                    && serde_json::from_str::<serde_json::Value>(&line)
                        .is_ok_and(|line| line["id"] == open)
                {
                    return true;
                }
            }
            false
        };
        tokio::time::timeout(Duration::from_secs(2), end)
            .await
            .unwrap_or(false)
    }

    /// Runs `work`, which has a long answer. When its caller goes away in the middle, this worker is not
    /// used again.
    pub async fn long<T>(&mut self, work: impl AsyncFnOnce(u16) -> T) -> T {
        self.long = true;
        let done = work(self.port).await;
        self.long = false;
        done
    }

    /// One line of JSON to the worker, and its answer with the same number.
    pub async fn request(
        &mut self,
        mut body: serde_json::Value,
        limit: Duration,
    ) -> Result<serde_json::Value, Error> {
        let id = self.next;
        self.next += 1;
        body["id"] = id.into();
        self.worker.write(body.to_string());
        self.open = Some(id);
        let answer = async {
            loop {
                match self.events.recv().await {
                    Some(Event::Output(line)) => {
                        let line: serde_json::Value =
                            serde_json::from_str(&line).unwrap_or_default();
                        if line["id"] == id {
                            self.open = None;
                            return match line["error"].as_str() {
                                Some(error) => Err(Error::Answer(error.into())),
                                None => Ok(line),
                            };
                        }
                    }
                    Some(Event::Exited { code, .. }) => {
                        return Err(Error::Worker(format!("it stopped with code {code:?}")));
                    }
                    Some(_) => {}
                    None => return Err(Error::Worker("it stopped".into())),
                }
            }
        };
        tokio::time::timeout(limit, answer)
            .await
            .unwrap_or_else(|_| Err(Error::Timeout("The local model".into(), limit)))
    }
}

/// How long a model stays after its last use. `None`: until the app stops.
pub type Keep = Option<Duration>;

/// The stored minutes: 0 to 10, a negative number for always, and the default for all else.
pub fn keep(setting: Option<&str>, default: u64) -> Keep {
    let minutes = match setting.map(|s| s.trim().parse::<f64>()) {
        Some(Ok(n)) if n.is_finite() => n.round(),
        _ => default as f64,
    };
    (minutes >= 0.0).then(|| Duration::from_secs(minutes.min(10.0) as u64 * 60))
}

#[derive(Default)]
struct Slot {
    running: Option<Running>,
    /// Counts the uses, so that an old timer does not stop a newer use.
    uses: u64,
}

/// Its end is the end of a use: the wait for the idle stop begins.
struct Timer {
    slot: Weak<Mutex<Slot>>,
    uses: u64,
    keep: Keep,
    runtime: Handle,
}

impl Drop for Timer {
    fn drop(&mut self) {
        let Some(keep) = self.keep else { return };
        let (slot, uses) = (self.slot.clone(), self.uses);
        self.runtime.spawn(async move {
            tokio::time::sleep(keep).await;
            let Some(slot) = slot.upgrade() else { return };
            let mut slot = slot.lock().await;
            if slot.uses == uses
                && let Some(old) = slot.running.take()
            {
                old.worker.stop().await;
            }
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Ready,
    /// It starts or it works.
    Busy,
}

/// A place for one model at a time.
#[derive(Clone, Default)]
pub struct Local {
    slot: Arc<Mutex<Slot>>,
    starts: Arc<AtomicBool>,
    /// The app ends. Nothing starts here any more.
    ended: Arc<AtomicBool>,
}

/// True until it goes away, also when the caller cancels the start.
pub struct Starts<'a>(&'a AtomicBool);

impl<'a> Starts<'a> {
    fn new(flag: &'a AtomicBool) -> Self {
        flag.store(true, Relaxed);
        Self(flag)
    }
}

impl Drop for Starts<'_> {
    fn drop(&mut self) {
        self.0.store(false, Relaxed);
    }
}

impl Local {
    /// Runs `work` with the model. Another model or a stopped worker starts first. A fault of the
    /// worker itself removes it, so that the next use starts a new one.
    pub async fn with<T>(
        &self,
        model: &str,
        keep: Keep,
        spec: impl FnOnce(u16) -> Result<Spec, Error>,
        work: impl AsyncFnOnce(&mut Running) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut slot = self.slot.lock().await;
        // After the lock: `end` waits for it too, so no start can slip in behind it.
        if self.ended.load(Relaxed) {
            return Err(Error::Worker("the app ends".into()));
        }
        slot.uses += 1;
        let fits = match &mut slot.running {
            Some(r) => r.model == model && !r.long && r.settles().await && r.lives(),
            None => false,
        };
        if !fits {
            if let Some(old) = slot.running.take() {
                old.worker.stop().await;
            }
            let port = free_port()?;
            let _starts = Starts::new(&self.starts);
            slot.running = Some(Running::start(model, port, spec(port)?).await?);
        }
        // Also when the caller cancels this future in the middle of the work.
        let _timer = Timer {
            slot: Arc::downgrade(&self.slot),
            uses: slot.uses,
            keep,
            runtime: Handle::current(),
        };
        let result = work(slot.running.as_mut().expect("just started")).await;
        let broken = matches!(
            result,
            Err(Error::Worker(_) | Error::Timeout(..) | Error::Unreachable(..))
        );
        if (broken || keep == Some(Duration::ZERO))
            && let Some(old) = slot.running.take()
        {
            old.worker.stop().await;
        }
        result
    }

    pub fn state(&self) -> State {
        match self.slot.try_lock() {
            Err(_) => State::Busy,
            Ok(slot) if slot.running.is_some() => State::Ready,
            Ok(_) => State::Stopped,
        }
    }

    /// For a worker that loads its model after its start.
    pub fn starting(&self) -> Starts<'_> {
        Starts::new(&self.starts)
    }

    /// A model starts now.
    pub fn loading(&self) -> bool {
        self.starts.load(Relaxed)
    }

    /// Stops this model when it still works on something that nobody waits for. When another use has the
    /// place already, that one looks at it itself.
    pub async fn stop_abandoned(&self, model: &str) {
        let Ok(mut slot) = self.slot.try_lock() else {
            return;
        };
        let busy = |r: &Running| r.model == model && (r.long || r.open.is_some());
        if slot.running.as_ref().is_some_and(busy)
            && let Some(old) = slot.running.take()
        {
            old.worker.stop().await;
        }
    }

    /// Waits for the end of the work and then stops, unless `stays` says no.
    pub async fn stop_unless(&self, stays: impl FnOnce() -> bool) -> bool {
        let mut slot = self.slot.lock().await;
        if stays() {
            return false;
        }
        if let Some(old) = slot.running.take() {
            old.worker.stop().await;
        }
        true
    }

    /// From now on each use is refused.
    pub fn refuse(&self) {
        self.ended.store(true, Relaxed);
    }

    /// Stops the model for ever.
    pub async fn end(&self) {
        self.refuse();
        self.stop().await;
    }

    pub async fn stop(&self) {
        if let Some(old) = self.slot.lock().await.running.take() {
            old.worker.stop().await;
        }
    }
}

fn free_port() -> Result<u16, Error> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| Error::Worker(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_folder_for_the_models() {
        let find = |home: Option<&str>, all: &[(&str, &str)]| {
            let var = |name: &str| {
                let own = all.iter().find(|(n, _)| *n == name);
                own.map(|(_, v)| OsString::from(v))
            };
            let hub = hub_in(home.map(Path::new), var);
            hub.map(|h| h.to_string_lossy().into_owned())
        };
        let all = [
            ("HF_HUB_CACHE", "/a"),
            ("HUGGINGFACE_HUB_CACHE", "/b"),
            ("HF_HOME", "/c"),
            ("HOME", "/d"),
        ];
        let wanted = ["/a", "/b", "/c/hub", "/d/.cache/huggingface/hub"];
        for (n, wanted) in wanted.into_iter().enumerate() {
            assert_eq!(find(None, &all[n..]).as_deref(), Some(wanted));
        }
        assert_eq!(
            find(None, &[("HF_HUB_CACHE", ""), ("HOME", "/d")]).as_deref(),
            Some(wanted[3])
        );
        assert_eq!(
            find(Some("/own"), &all).as_deref(),
            Some("/own/hub"),
            "the one of the app"
        );
        assert_eq!(find(None, &[]), None);

        // The worker gets exactly this folder.
        for models in [None, Some("/own".into())] {
            let programs = Programs {
                mlx: Some("/worker".into()),
                models,
                ..Programs::default()
            };
            let spec = programs.mlx_spec(&[]).unwrap();
            let hub = programs.hub_folder().unwrap().into_os_string();
            for name in ["HF_HUB_CACHE", "HUGGINGFACE_HUB_CACHE"] {
                let own = spec.env.iter().find(|(n, _)| n == name);
                assert_eq!(own.unwrap().1, hub);
            }
        }
    }

    #[test]
    fn the_offline_switch() {
        for on in ["1", "true", "ON", "Yes"] {
            assert!(is_offline(Some(on)), "{on}");
        }
        for off in [None, Some(""), Some("0"), Some("false"), Some("off")] {
            assert!(!is_offline(off), "{off:?}");
        }
    }
}
