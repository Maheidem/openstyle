//! One local model in its own process: started when it is needed, kept for a while, then stopped.

use crate::http::Error;
use openstyle_workers::{Event, Ready, Spec, Worker};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::{Mutex, mpsc::UnboundedReceiver};

/// The programs of the app. `None`: this build does not have it.
#[derive(Clone, Debug, Default)]
pub struct Programs {
    /// The MLX worker, for speech and for the cleanup.
    pub mlx: Option<PathBuf>,
    pub whisper: Option<PathBuf>,
    pub whisper_models: Option<PathBuf>,
    /// The Hugging Face folder with the models. `None`: the one of the environment.
    pub models: Option<PathBuf>,
}

impl Programs {
    /// The MLX worker never downloads by itself: a missing model is an error, and not some
    /// gigabytes that nobody asked for.
    pub fn mlx_spec(&self, args: &[&str]) -> Result<Spec, Error> {
        let program = self.mlx.as_ref();
        let program =
            program.ok_or_else(|| Error::Setup("This build has no MLX worker.".into()))?;
        let mut spec = Spec::new(program, Ready::Json);
        spec.args = args.iter().map(Into::into).collect();
        spec.env = vec![
            ("PYTHONUNBUFFERED".into(), "1".into()),
            ("HF_HUB_OFFLINE".into(), "1".into()),
        ];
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
    next: u64,
}

impl Running {
    async fn start(model: &str, port: u16, mut spec: Spec) -> Result<Self, Error> {
        spec.restarts = 0; // the next dictation starts it again
        let (worker, mut events) = Worker::start(spec)
            .await
            .map_err(|e| Error::Worker(e.to_string()))?;
        // The worker tells its port in the ready line.
        let mut port = port;
        while let Ok(event) = events.try_recv() {
            if let Event::Ready {
                line: Some(line), ..
            } = event
                && let Some(own) = line["port"].as_u64()
            {
                port = own as u16;
            }
        }
        Ok(Self {
            model: model.into(),
            worker,
            events,
            port,
            next: 1,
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
        let answer = async {
            loop {
                match self.events.recv().await {
                    Some(Event::Output(line)) => {
                        let line: serde_json::Value =
                            serde_json::from_str(&line).unwrap_or_default();
                        if line["id"] == id {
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

/// A place for one model at a time.
#[derive(Clone, Default)]
pub struct Local(Arc<Mutex<Slot>>);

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
        let mut slot = self.0.lock().await;
        slot.uses += 1;
        let fits = slot
            .running
            .as_mut()
            .is_some_and(|r| r.model == model && r.lives());
        if !fits {
            if let Some(old) = slot.running.take() {
                old.worker.stop().await;
            }
            let port = free_port()?;
            slot.running = Some(Running::start(model, port, spec(port)?).await?);
        }
        let result = work(slot.running.as_mut().expect("just started")).await;
        let broken = matches!(
            result,
            Err(Error::Worker(_) | Error::Timeout(..) | Error::Unreachable(..))
        );
        if broken || keep == Some(Duration::ZERO) {
            if let Some(old) = slot.running.take() {
                old.worker.stop().await;
            }
        } else if let Some(keep) = keep {
            let (local, uses) = (self.clone(), slot.uses);
            tokio::spawn(async move {
                tokio::time::sleep(keep).await;
                let mut slot = local.0.lock().await;
                if slot.uses == uses
                    && let Some(old) = slot.running.take()
                {
                    old.worker.stop().await;
                }
            });
        }
        result
    }

    pub async fn stop(&self) {
        if let Some(old) = self.0.lock().await.running.take() {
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
