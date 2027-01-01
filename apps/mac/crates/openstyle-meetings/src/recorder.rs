//! Records one meeting: the microphone and the sound of the Mac in two files, with one clock
//! (`meeting-recorder.ts`). `macos-meeting-capture` gives the sound.
//!
//! The Electron app has a second way, with a hidden browser window, for the time when this helper
//! fails. Here the helper starts again, and silence fills the gap.

use crate::{
    frames::{Frames, Line, line},
    merge::Channel,
    tracks::{self, MIC, RATE, SYSTEM, Track, now_ms},
    works::{Hold, Works},
};
use rustix::process::{Pid, Signal, kill_process};
use serde::Serialize;
use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};

/// The sound goes to the disk so often.
const FLUSH: Duration = Duration::from_secs(5);
/// The question of macOS for the microphone can take longer, so after this time the recording goes on
/// and waits for its sound.
const START: Duration = Duration::from_secs(5);
/// The helper gets this time to close the microphone and to give its last sound.
const END: Duration = Duration::from_secs(4);
/// A recording needs so much free space.
const FREE: u64 = 2 << 30;
/// After so many new starts in a row the recording ends.
const TRIES: u32 = 3;
/// A helper that works so long starts a new row.
const GOOD: Duration = Duration::from_secs(10);
const AGAIN: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Mic {
    #[default]
    Default,
    Uid(String),
    /// Exactly one device must have it. The helper never takes another microphone and says nothing.
    Name(String),
}

pub struct Setup {
    /// `macos-meeting-capture`
    pub helper: PathBuf,
    pub mic: Mic,
    /// The folder of this meeting. It must be there.
    pub folder: PathBuf,
    pub meeting_id: String,
    /// The recording ends by itself after so much recorded time.
    pub longest: Duration,
    /// The end of the app also waits for the helper.
    pub works: Works,
}

/// The empty files of a recording. Another copy of the app sees their locks.
pub struct Tracks {
    mic: Track,
    system: Track,
}

impl Tracks {
    pub fn create(folder: &Path) -> io::Result<Self> {
        Ok(Self {
            mic: Track::create(&folder.join(MIC))?,
            system: Track::create(&folder.join(SYSTEM))?,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Not enough disk space to record. Openstyle needs 2 GB, and this Mac has {0:.1} GB.")]
    Full(f64),
    #[error("The microphone is not there. Connect it, or choose another one.")]
    NoMic,
    /// Its text is for the log: it is a code of the helper or a fault of macOS.
    #[error("The recording did not start. Check your microphone, then try again.")]
    Helper(String),
    #[error("The recording cannot be saved: {0}")]
    File(#[from] io::Error),
    #[error("The recording has ended.")]
    Ended,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// `now - started_at` is the recorded time, because each pause moves it. For the clock on the
    /// screen.
    pub started_at: i64,
    /// The clock stands still since then.
    pub paused_at: Option<i64>,
    /// How loud the channels are, from 0 to 1.
    pub mic: f64,
    pub system: f64,
    /// The microphone is gone, and the sound of the Mac goes on.
    pub mic_lost: bool,
}

/// What stays in the row of the meeting.
#[derive(Clone, Debug, PartialEq)]
pub struct End {
    pub started_at: i64,
    pub ended_at: i64,
    /// Without the pauses.
    pub duration_ms: i64,
    /// The recording could not go on. What it has until then is saved.
    pub failed: bool,
    pub fault: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Epoch {
    reason: &'static str,
    wallclock_ms: i64,
    mic_samples: u64,
    system_samples: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Marker {
    wallclock_ms: f64,
    total_samples: f64,
}

/// `sync.json`, with the names of the Electron app.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Journal {
    meeting_id: String,
    sample_rate: u32,
    mic_t0: Option<i64>,
    system_t0: Option<i64>,
    mic_samples: u64,
    system_samples: u64,
    sync_markers: Vec<Marker>,
    /// Both channels have one clock, so they cannot drift.
    shared_clock: bool,
    dropped_frames: u64,
    epochs: Vec<Epoch>,
}

enum Ask {
    Pause(oneshot::Sender<Result<(), Error>>),
    Resume(oneshot::Sender<Result<(), Error>>),
    /// The Mac slept, and the tracks have no sound of that time.
    Woke,
    Stop,
}

/// A recording that runs. It ends well also when nobody holds this value any more.
pub struct Recorder {
    asks: mpsc::UnboundedSender<Ask>,
    state: watch::Receiver<State>,
    end: watch::Receiver<Option<End>>,
}

impl Recorder {
    /// Returns when the helper records, or when it waits for the answer of the person to macOS.
    pub async fn start(setup: Setup, tracks: Tracks) -> Result<Self, Error> {
        let disk = rustix::fs::statvfs(&setup.folder).map_err(io::Error::from)?;
        let free = disk.f_bavail.saturating_mul(disk.f_frsize);
        if free < FREE {
            return Err(Error::Full(free as f64 / (1u64 << 30) as f64));
        }
        let (helper, first) = Helper::begin(&setup).await?;
        let started_at = now_ms();
        let (tell, state) = watch::channel(State {
            started_at,
            ..State::default()
        });
        let work = Work {
            mic: tracks.mic,
            system: tracks.system,
            journal: Journal {
                meeting_id: setup.meeting_id.clone(),
                sample_rate: RATE,
                mic_t0: None,
                system_t0: None,
                mic_samples: 0,
                system_samples: 0,
                sync_markers: vec![],
                shared_clock: true,
                dropped_frames: 0,
                epochs: vec![],
            },
            setup,
            tell,
            started_at,
            paused: Duration::ZERO,
            began: Instant::now(),
            gap: false,
            fault: None,
        };
        let (asks, asked) = mpsc::unbounded_channel();
        let (done, end) = watch::channel(None);
        tokio::spawn(async move {
            let end = work.run(helper, first, asked).await;
            done.send_replace(Some(end));
        });
        Ok(Self { asks, state, end })
    }

    pub fn state(&self) -> watch::Receiver<State> {
        self.state.clone()
    }

    async fn ask(
        &self,
        ask: impl FnOnce(oneshot::Sender<Result<(), Error>>) -> Ask,
    ) -> Result<(), Error> {
        let (tell, told) = oneshot::channel();
        self.asks.send(ask(tell)).map_err(|_| Error::Ended)?;
        told.await.map_err(|_| Error::Ended)?
    }

    /// Returns when the microphone is closed.
    pub async fn pause(&self) -> Result<(), Error> {
        self.ask(Ask::Pause).await
    }

    /// After an error the recording is still paused, and the person can try again or stop.
    pub async fn resume(&self) -> Result<(), Error> {
        self.ask(Ask::Resume).await
    }

    pub fn woke(&self) {
        let _ = self.asks.send(Ask::Woke);
    }

    /// Asks for the end, and does not wait for it.
    pub fn leave(&self) {
        let _ = self.asks.send(Ask::Stop);
    }

    /// Ends the recording and saves it. After its end, it gives the same answer again.
    pub async fn stop(&self) -> End {
        self.leave();
        self.ended().await
    }

    /// Waits for the end: a stop, the longest time, or a fault.
    pub async fn ended(&self) -> End {
        let mut end = self.end.clone();
        let end = end.wait_for(Option::is_some).await;
        // The work never ends without an answer, except after a panic.
        end.ok().and_then(|e| e.clone()).unwrap_or(End {
            started_at: self.state.borrow().started_at,
            ended_at: now_ms(),
            duration_ms: 0,
            failed: true,
            fault: Some("The recording stopped by itself.".into()),
        })
    }
}

enum Heard {
    Sound(Channel, Vec<u8>),
    Line(Line),
}

/// One run of the helper.
struct Helper {
    /// `None`: it is gone.
    child: Option<Child>,
    hold: Option<Hold>,
    heard: mpsc::UnboundedReceiver<Heard>,
    /// They end when the helper has closed its outputs.
    readers: [JoinHandle<()>; 2],
}

/// When nobody waits for its end, for example because the person stops while it starts.
impl Drop for Helper {
    fn drop(&mut self) {
        let (child, hold) = (self.child.take(), self.hold.take());
        if let (Some(mut child), Ok(runtime)) = (child, tokio::runtime::Handle::try_current()) {
            runtime.spawn(async move {
                let _ = child.kill().await;
                drop(hold);
            });
        }
    }
}

impl Helper {
    fn start(setup: &Setup) -> Result<Self, Error> {
        let hold = setup.works.hold().ok_or(Error::Ended)?;
        let mut command = Command::new(&setup.helper);
        match &setup.mic {
            Mic::Default => command.args(["--mic", "default"]),
            Mic::Uid(uid) => command.args(["--mic-uid", uid]),
            Mic::Name(name) => command.args(["--mic-name", name]),
        };
        let command = command.stdin(Stdio::null()).stdout(Stdio::piped());
        let child = command.stderr(Stdio::piped()).kill_on_drop(true).spawn();
        let mut child = child.map_err(|e| Error::Helper(e.to_string()))?;
        let (tell, heard) = mpsc::unbounded_channel();
        let mut sound = child.stdout.take().expect("piped");
        let sounds = tell.clone();
        let sound = tokio::spawn(async move {
            let (mut frames, mut bytes) = (Frames::default(), vec![0; 64 << 10]);
            while let Ok(count @ 1..) = sound.read(&mut bytes).await {
                let Ok(all) = frames.push(&bytes[..count]) else {
                    let fault = Line::Fault("the sound of the helper is broken".into());
                    let _ = sounds.send(Heard::Line(fault));
                    return;
                };
                for (channel, sound) in all {
                    let _ = sounds.send(Heard::Sound(channel, sound));
                }
            }
        });
        let mut lines = BufReader::new(child.stderr.take().expect("piped")).lines();
        let lines = tokio::spawn(async move {
            while let Ok(Some(text)) = lines.next_line().await {
                let _ = tell.send(Heard::Line(line(&text)));
            }
        });
        Ok(Self {
            child: Some(child),
            hold: Some(hold),
            heard,
            readers: [sound, lines],
        })
    }

    async fn begin(setup: &Setup) -> Result<(Self, Option<Heard>), Error> {
        let mut helper = Self::start(setup)?;
        let first = tokio::select! {
            first = helper.ready() => first,
            () = setup.works.stops() => Err(Error::Ended),
        };
        match first {
            Ok(first) => Ok((helper, first)),
            Err(e) => {
                helper.stop().await;
                Err(e)
            }
        }
    }

    /// Waits for the first sign that it records, and gives the sound that came with it.
    async fn ready(&mut self) -> Result<Option<Heard>, Error> {
        let sign = async {
            loop {
                match self.heard.recv().await {
                    Some(Heard::Line(Line::Ready)) => return Ok(None),
                    Some(sound @ Heard::Sound(..)) => return Ok(Some(sound)),
                    Some(Heard::Line(Line::Fault(text))) => {
                        return Err(match text.starts_with("ERR_MIC_NOT_") {
                            true => Error::NoMic,
                            false => Error::Helper(text),
                        });
                    }
                    Some(Heard::Line(_)) => {}
                    None => return Err(Error::Helper("the capture helper stopped".into())),
                }
            }
        };
        tokio::time::timeout(START, sign).await.unwrap_or(Ok(None))
    }

    /// Closes the microphone, and gives the sound that was still on its way.
    async fn stop(mut self) -> Vec<Heard> {
        let Some(child) = &mut self.child else {
            return vec![];
        };
        if let Some(id) = child.id().and_then(|id| Pid::from_raw(id as i32)) {
            let _ = kill_process(id, Signal::TERM);
        }
        let [sound, lines] = &mut self.readers;
        let all = async { tokio::join!(sound, lines, child.wait()) };
        if tokio::time::timeout(END, all).await.is_err() {
            let _ = child.kill().await; // and waits until the microphone is closed
            self.readers.iter().for_each(JoinHandle::abort);
        }
        self.child = None;
        let mut last = vec![];
        while let Ok(heard) = self.heard.try_recv() {
            last.push(heard);
        }
        last
    }
}

struct Work {
    setup: Setup,
    tell: watch::Sender<State>,
    mic: Track,
    system: Track,
    journal: Journal,
    started_at: i64,
    /// All pauses that have ended.
    paused: Duration,
    began: Instant,
    /// The helper started again, and silence must fill the time without it.
    gap: bool,
    fault: Option<String>,
}

/// Why `record` ends.
enum Why {
    Stop,
    Pause(oneshot::Sender<Result<(), Error>>),
    /// The helper is gone, or its sound is broken.
    Helper(String),
    /// Nothing can be saved any more.
    Disk(io::Error),
}

impl Work {
    async fn run(
        mut self,
        helper: Helper,
        first: Option<Heard>,
        mut asks: mpsc::UnboundedReceiver<Ask>,
    ) -> End {
        self.epoch("start");
        let mut failed = false;
        let mut helper = Some(helper);
        let mut first = first;
        // Faults in a row, without a good time between them.
        let mut tries = 0;
        while let Some(mut now) = helper.take() {
            let began = Instant::now();
            let why = self.record(&mut now, first.take(), &mut asks).await;
            let last = now.stop().await;
            if !matches!(why, Why::Helper(_) | Why::Disk(_)) {
                last.into_iter().for_each(|heard| _ = self.hear(heard));
            }
            if began.elapsed() > GOOD {
                tries = 0;
            }
            match why {
                Why::Stop => break,
                Why::Disk(e) => {
                    self.fault = Some(format!("The sound cannot be saved: {e}"));
                    failed = true;
                    break;
                }
                Why::Pause(told) => match self.pause(told, &mut asks).await {
                    Some((next, sound)) => (helper, first) = (Some(next), sound),
                    None => break,
                },
                Why::Helper(text) => {
                    eprintln!("The recorder of a meeting stopped: {text}");
                    let words =
                        "The recorder stopped for a moment, so a part of the sound is missing.";
                    self.fault.get_or_insert(words.into());
                    self.epoch("fallback");
                    self.gap = true;
                    self.tell.send_modify(|s| s.mic_lost = false);
                    tokio::select! {
                        next = again(&self.setup, &mut tries) => match next {
                            Some((next, sound)) => (helper, first) = (Some(next), sound),
                            None => {
                                failed = true;
                                let words = "The recording stopped by itself. The sound until then is saved.";
                                self.fault = Some(words.into());
                            }
                        },
                        () = stop_asked(&mut asks) => {}
                    }
                }
            }
        }
        self.finish(failed)
    }

    /// Takes the sound until something ends it.
    async fn record(
        &mut self,
        helper: &mut Helper,
        first: Option<Heard>,
        asks: &mut mpsc::UnboundedReceiver<Ask>,
    ) -> Why {
        if let Some(fault) = first.and_then(|heard| self.hear(heard)) {
            return Why::Helper(fault);
        }
        let left = self.setup.longest.saturating_sub(self.recorded());
        let longest = tokio::time::sleep(left);
        tokio::pin!(longest);
        let mut flush = tokio::time::interval(FLUSH);
        loop {
            tokio::select! {
                // A stop does not wait behind the sound.
                biased;
                ask = asks.recv() => match ask {
                    Some(Ask::Pause(told)) => return Why::Pause(told),
                    Some(Ask::Resume(told)) => _ = told.send(Ok(())),
                    Some(Ask::Woke) => self.epoch("resume"),
                    Some(Ask::Stop) | None => return Why::Stop,
                },
                () = &mut longest => return Why::Stop,
                _ = flush.tick() => {
                    if let Err(e) = self.save() {
                        return Why::Disk(e);
                    }
                }
                heard = helper.heard.recv() => {
                    let Some(heard) = heard else {
                        return Why::Helper("the capture helper stopped".into());
                    };
                    if let Some(fault) = self.hear(heard) {
                        return Why::Helper(fault);
                    }
                }
            }
        }
    }

    /// The fault, when the helper cannot go on.
    fn hear(&mut self, heard: Heard) -> Option<String> {
        match heard {
            Heard::Sound(channel, sound) => self.sound(channel, &sound),
            Heard::Line(Line::Level(channel, level)) => self.tell.send_modify(|s| match channel {
                Channel::Mic => s.mic = level,
                Channel::System => s.system = level,
            }),
            Heard::Line(Line::Sync {
                wallclock_ms,
                samples,
            }) => {
                self.journal.sync_markers.push(Marker {
                    wallclock_ms,
                    total_samples: samples,
                });
                self.write_journal();
            }
            Heard::Line(Line::Lost(count)) => {
                self.journal.dropped_frames = self.journal.dropped_frames.max(count);
            }
            Heard::Line(Line::MicLost) => {
                self.fault.get_or_insert(
                    "The microphone went away, so your voice is missing from then on.".into(),
                );
                self.tell.send_modify(|s| (s.mic, s.mic_lost) = (0.0, true));
            }
            Heard::Line(Line::Fault(text)) => return Some(text),
            Heard::Line(Line::Ready | Line::Other) => {}
        }
        None
    }

    fn sound(&mut self, channel: Channel, sound: &[u8]) {
        let samples = sound.len() as u64 / 2;
        if samples == 0 {
            return;
        }
        if self.journal.mic_t0.is_none() {
            let now = now_ms();
            (self.journal.mic_t0, self.journal.system_t0) = (Some(now), Some(now));
            self.write_journal();
        }
        if std::mem::take(&mut self.gap) {
            // Both tracks get the same length, so that they stay together.
            let first = self.journal.mic_t0.unwrap_or(self.started_at);
            let recorded = now_ms() - first - self.paused.as_millis() as i64;
            let wanted = (recorded.max(0) as u64 * u64::from(RATE) / 1000).saturating_sub(samples);
            self.fill(wanted);
        }
        let track = match channel {
            Channel::Mic => &mut self.mic,
            Channel::System => &mut self.system,
        };
        track.push(&sound[..samples as usize * 2]);
    }

    /// Makes both tracks equal, and at least so long.
    fn fill(&mut self, samples: u64) {
        let all = samples.max(self.mic.samples()).max(self.system.samples());
        for track in [&mut self.mic, &mut self.system] {
            track.push_silence(all - track.samples());
        }
    }

    /// Waits for the end of the pause. `None`: the recording ends.
    async fn pause(
        &mut self,
        told: oneshot::Sender<Result<(), Error>>,
        asks: &mut mpsc::UnboundedReceiver<Ask>,
    ) -> Option<(Helper, Option<Heard>)> {
        let began = Instant::now();
        self.fill(0);
        self.epoch("pause");
        self.tell
            .send_modify(|s| (s.paused_at, s.mic, s.system) = (Some(now_ms()), 0.0, 0.0));
        let _ = told.send(self.save().map_err(Error::File));
        let next = loop {
            match asks.recv().await {
                Some(Ask::Pause(told)) => _ = told.send(Ok(())),
                Some(Ask::Woke) => {}
                Some(Ask::Stop) | None => break None,
                Some(Ask::Resume(told)) => match Helper::begin(&self.setup).await {
                    Ok(next) => break Some((told, next)),
                    Err(e) => _ = told.send(Err(e)),
                },
            }
        };
        // The start of the helper belongs to the pause.
        self.paused += began.elapsed();
        let (told, next) = next?;
        self.epoch("resume");
        let started_at = self.started_at + self.paused.as_millis() as i64;
        self.tell.send_modify(|s| {
            *s = State {
                started_at,
                ..State::default()
            }
        });
        let _ = told.send(Ok(()));
        Some(next)
    }

    fn recorded(&self) -> Duration {
        self.began.elapsed().saturating_sub(self.paused)
    }

    fn epoch(&mut self, reason: &'static str) {
        self.journal.epochs.push(Epoch {
            reason,
            wallclock_ms: now_ms(),
            mic_samples: self.mic.samples(),
            system_samples: self.system.samples(),
        });
        self.write_journal();
    }

    fn write_journal(&mut self) {
        self.journal.mic_samples = self.mic.samples();
        self.journal.system_samples = self.system.samples();
        // A rule (`style-ecosystem-orchestrator`, 2027-01-01): a fault of this file goes to the log and never ends a
        // recording. The sound counts more: without this file, the tracks are still complete. The next write can work.
        if let Err(e) = tracks::write_journal(&self.setup.folder, &self.journal) {
            eprintln!("The times of a recording were not saved: {e}");
        }
    }

    fn save(&mut self) -> io::Result<()> {
        self.mic.flush()?;
        self.system.flush()?;
        self.write_journal();
        Ok(())
    }

    fn finish(mut self, mut failed: bool) -> End {
        for track in [&mut self.mic, &mut self.system] {
            if let Err(e) = track.finish() {
                self.fault = Some(format!("The sound cannot be saved: {e}"));
                failed = true;
            }
        }
        self.write_journal();
        End {
            started_at: self.started_at,
            ended_at: now_ms(),
            duration_ms: self.recorded().as_millis() as i64,
            failed,
            fault: self.fault,
        }
    }
}

/// Starts the helper again. `None`: it failed too often.
async fn again(setup: &Setup, tries: &mut u32) -> Option<(Helper, Option<Heard>)> {
    while *tries < TRIES {
        *tries += 1;
        if *tries > 1 {
            tokio::time::sleep(AGAIN).await;
        }
        if let Ok(next) = Helper::begin(setup).await {
            return Some(next);
        }
    }
    None
}

/// While the helper starts again, the person can only stop.
async fn stop_asked(asks: &mut mpsc::UnboundedReceiver<Ask>) {
    loop {
        match asks.recv().await {
            Some(Ask::Pause(told) | Ask::Resume(told)) => {
                let text = "the microphone starts again. Try it in a moment.".into();
                let _ = told.send(Err(Error::Helper(text)));
            }
            Some(Ask::Woke) => {}
            Some(Ask::Stop) | None => return,
        }
    }
}
