//! The small programs of the app that talk to macOS: the hotkeys, the paste, and the sound of other
//! apps. Each one is a process of its own, so that a crash does not take the app with it.

use crate::{
    RT,
    keys::{Edge, FN_ALONE, Matcher},
};
use openstyle_model::{CoreError, HeldSound};
use openstyle_workers::{Event, Ready, Spec, Worker, run};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{sync::Mutex, task::JoinHandle, time::Instant};

/// The volume of the other apps while a person dictates.
const QUIET: f64 = 0.15;
const LIMIT: Duration = Duration::from_secs(5);
/// After the last failed restart of the listener.
const AGAIN: Duration = Duration::from_secs(60);

/// Swift gets the hotkey here. The calls come from a thread of Rust, in their order.
#[uniffi::export(with_foreign)]
pub trait HotkeyListener: Send + Sync {
    fn down(&self);
    fn up(&self);
    /// `None`: it works. A text: it does not, and Rust tries again by itself.
    fn fault(&self, text: Option<String>);
}

/// One hotkey. It listens until `stop`, or until this value goes away.
#[derive(uniffi::Object)]
pub struct Hotkey {
    stop: tokio::sync::watch::Sender<bool>,
    work: std::sync::Mutex<Option<JoinHandle<()>>>,
}

#[uniffi::export]
impl Hotkey {
    /// Returns when the process is gone. After it, the listener gets no call.
    pub fn stop(&self) {
        let _ = self.stop.send(true);
        let work = self.work.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(work) = work {
            let _ = RT.block_on(work);
        }
    }
}

/// What the app changed in the sound of the Mac, to give it back.
#[derive(Default)]
struct Sound {
    volume: Option<(u64, f64)>,
    paused: bool,
}

#[derive(uniffi::Object)]
pub struct Helpers {
    folder: PathBuf,
    /// One change after the other: a give-back waits for the change before it.
    sound: Arc<Mutex<Sound>>,
}

#[uniffi::export]
impl Helpers {
    /// `folder` holds the programs with the names of the Electron app.
    #[uniffi::constructor]
    pub fn new(folder: String) -> Arc<Self> {
        Arc::new(Self {
            folder: folder.into(),
            sound: Arc::default(),
        })
    }

    /// Needs the Accessibility permission of macOS. Ask for it before.
    pub fn listen(&self, accelerator: String, listener: Arc<dyn HotkeyListener>) -> Arc<Hotkey> {
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let work = RT.spawn(listen(
            self.folder.join("macos-key-listener"),
            accelerator,
            listener,
            stopped,
        ));
        Arc::new(Hotkey {
            stop,
            work: std::sync::Mutex::new(Some(work)),
        })
    }

    /// Presses Command and V in the app in front.
    pub async fn paste(&self) -> Result<(), CoreError> {
        let program = self.folder.join("macos-fast-paste");
        let done = RT.spawn(async move { run(program, &["v"], LIMIT).await });
        let output = done
            .await
            .expect("no panic")
            .map_err(|e| failed(e.to_string()))?;
        match output.status.code() {
            Some(0) => Ok(()),
            Some(2) => Err(CoreError::Setup {
                text: "Turn on Accessibility for Openstyle in System Settings.".into(),
            }),
            _ => Err(failed(
                String::from_utf8_lossy(&output.stderr).trim().into(),
            )),
        }
    }

    /// Makes the other apps quiet, and also pauses the media with `Pause`. A Mac without a volume
    /// control or without media is no error.
    pub async fn hold_sound(&self, how: HeldSound) {
        let (volume, media) = self.programs();
        let sound = self.sound.clone();
        let work = RT.spawn(async move {
            let mut sound = sound.lock().await;
            let quiet = async {
                let output = ask(&volume, &["get"]).await?;
                let now: serde_json::Value = serde_json::from_slice(&output).ok()?;
                let (device, level) = (now["deviceId"].as_u64()?, now["volume"].as_f64()?);
                if level > QUIET {
                    ask(&volume, &["set", &QUIET.to_string(), &device.to_string()]).await?;
                }
                Some((device, level))
            };
            let pause = async { ask(&media, &["pause"]).await.is_some() };
            let (first, second) = (sound.volume.is_none(), !sound.paused);
            let (volume, paused) =
                tokio::join!(async { if first { quiet.await } else { None } }, async {
                    second && how == HeldSound::Pause && pause.await
                },);
            sound.volume = sound.volume.or(volume);
            sound.paused |= paused;
        });
        let _ = work.await;
    }

    pub async fn release_sound(&self) {
        let _ = RT.spawn(self.give_back()).await;
    }

    /// The same, for the end of the app.
    pub fn release_sound_now(&self) {
        RT.block_on(self.give_back());
    }
}

impl Helpers {
    fn programs(&self) -> (PathBuf, PathBuf) {
        let program = |name| self.folder.join(name);
        (
            program("macos-output-volume"),
            program("macos-media-control"),
        )
    }

    fn give_back(&self) -> impl Future<Output = ()> + Send + 'static {
        let ((volume, media), sound) = (self.programs(), self.sound.clone());
        async move {
            let mut sound = sound.lock().await;
            // One more try soon. After it, the old state stays known for the next call.
            for wait in [0, 200] {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                if let Some((device, level)) = sound.volume {
                    let level = level.to_string();
                    let own = ask(&volume, &["set", &level, &device.to_string()]).await;
                    // The device can be gone, for example a headset. Then the one that is there now.
                    if own.is_some() || ask(&volume, &["set", &level]).await.is_some() {
                        sound.volume = None;
                    }
                }
                if sound.paused && ask(&media, &["resume"]).await.is_some() {
                    sound.paused = false;
                }
                if sound.volume.is_none() && !sound.paused {
                    return;
                }
            }
        }
    }
}

fn failed(text: String) -> CoreError {
    CoreError::Helper { text }
}

/// The output of a helper that worked.
async fn ask(program: &PathBuf, args: &[&str]) -> Option<Vec<u8>> {
    let output = run(program, args, LIMIT).await.ok()?;
    output.status.success().then_some(output.stdout)
}

async fn listen(
    program: PathBuf,
    accelerator: String,
    listener: Arc<dyn HotkeyListener>,
    mut stopped: tokio::sync::watch::Receiver<bool>,
) {
    let mut spec = Spec::new(program, Ready::Output);
    spec.args = vec![accelerator.clone().into()];
    let mouse = accelerator.split('+').map(str::trim);
    let mouse = mouse.filter(|p| p.to_lowercase().starts_with("mousebutton"));
    spec.args.extend(mouse.map(Into::into));
    spec.start_timeout = Duration::from_secs(10);
    let mut keys = Matcher::new(&accelerator);
    let tell = |edge: Option<Edge>| match edge {
        Some(Edge::Down) => listener.down(),
        Some(Edge::Up) => listener.up(),
        None => {}
    };
    loop {
        let start = tokio::select! {
            start = Worker::start(spec.clone()) => start,
            _ = stopped.changed() => return,
        };
        let fault = match start {
            Err(error) => error.to_string(),
            Ok((worker, mut events)) => {
                let (mut press, mut due) = (None, Instant::now());
                let end = loop {
                    let event = tokio::select! {
                        event = events.recv() => event,
                        () = tokio::time::sleep_until(due), if press.is_some() => {
                            press = None;
                            tell(keys.alone());
                            continue;
                        }
                        _ = stopped.changed() => break None,
                    };
                    match event {
                        Some(Event::Output(line)) => {
                            tell(keys.line(&line));
                            if keys.waits() != press {
                                (press, due) = (keys.waits(), Instant::now() + FN_ALONE);
                            }
                        }
                        Some(Event::Ready { .. }) => listener.fault(None),
                        Some(Event::Exited { code, restart_in }) => {
                            press = None;
                            tell(keys.reset());
                            if restart_in.is_none() {
                                break Some(format!("the hotkey helper stopped (code {code:?})"));
                            }
                        }
                        Some(_) => {}
                        None => break Some("the hotkey helper stopped".into()),
                    }
                };
                worker.stop().await;
                match end {
                    Some(fault) => fault,
                    None => return,
                }
            }
        };
        listener.fault(Some(fault));
        tokio::select! {
            () = tokio::time::sleep(AGAIN) => {}
            _ = stopped.changed() => return,
        }
    }
}
