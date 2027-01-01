//! The recording of a meeting with a false capture helper: pauses, faults, and what is on the disk.

mod common;

use openstyle_meetings::{
    recorder::{End, Error, Mic, Recorder, Setup, Tracks},
    tracks::{self, MIC, SYSTEM},
    works::Works,
};
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

struct Case(tempfile::TempDir);

impl Case {
    /// What each start of the helper does. The last one also counts for all others.
    fn new(modes: &[&str]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let helper = folder.path().join("macos-meeting-capture");
        std::os::unix::fs::symlink(common::PROGRAM, helper).unwrap();
        fs::create_dir(folder.path().join("m")).unwrap();
        for (i, mode) in modes.iter().enumerate() {
            fs::write(folder.path().join(format!("capture.{}", i + 1)), mode).unwrap();
        }
        fs::write(folder.path().join("capture"), modes.last().unwrap()).unwrap();
        Self(folder)
    }
    fn folder(&self) -> PathBuf {
        self.0.path().join("m")
    }
    fn setup(&self) -> Setup {
        Setup {
            helper: self.0.path().join("macos-meeting-capture"),
            mic: Mic::Default,
            folder: self.folder(),
            meeting_id: "m1".into(),
            longest: Duration::from_secs(60),
            works: Works::default(),
        }
    }
    async fn start(&self) -> Recorder {
        begin(self.setup()).await.unwrap()
    }
    fn calls(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.0.path().join("calls")).unwrap_or_default();
        calls.lines().map(Into::into).collect()
    }
    fn journal(&self) -> Value {
        serde_json::from_slice(&fs::read(self.folder().join("sync.json")).unwrap()).unwrap()
    }
    fn reasons(&self) -> Vec<String> {
        let journal = self.journal();
        let epochs = journal["epochs"].as_array().unwrap().iter();
        epochs
            .map(|e| e["reason"].as_str().unwrap().into())
            .collect()
    }
    /// The samples of both tracks. The journal and the header must say the same.
    fn tracks(&self) -> (Vec<i16>, Vec<i16>) {
        let read = |name| {
            let sound = tracks::read(&self.folder().join(name)).unwrap();
            let size = fs::metadata(self.folder().join(name)).unwrap().len();
            assert_eq!(
                (sound.rate, size),
                (16_000, 44 + 2 * sound.pcm.len() as u64)
            );
            sound.pcm
        };
        let (mic, system, journal) = (read(MIC), read(SYSTEM), self.journal());
        assert_eq!(journal["micSamples"], mic.len());
        assert_eq!(journal["systemSamples"], system.len());
        (mic, system)
    }
}

async fn begin(setup: Setup) -> Result<Recorder, Error> {
    let tracks = Tracks::create(&setup.folder)?;
    Recorder::start(setup, tracks).await
}

fn ms(ms: u64) -> tokio::time::Sleep {
    tokio::time::sleep(Duration::from_millis(ms))
}

/// The values of a track without the repeats: `[101, 0, 201]`.
fn runs(track: &[i16]) -> Vec<i16> {
    let mut all = track.to_vec();
    all.dedup();
    all
}

fn seconds(track: &[i16]) -> f64 {
    track.len() as f64 / 16_000.0
}

fn good(end: &End) {
    assert!(!end.failed && end.fault.is_none(), "{end:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_tracks_and_one_clock() {
    let case = Case::new(&["good"]);
    let recorder = case.start().await;
    let mut state = recorder.state();
    let loud = state.wait_for(|s| s.mic == 0.25 && s.system == 0.5).await;
    assert!(loud.unwrap().paused_at.is_none());
    ms(600).await;
    let end = recorder.stop().await;
    good(&end);
    assert_eq!(recorder.stop().await, end, "the same answer again");
    assert!(matches!(recorder.pause().await, Err(Error::Ended)));
    let (mic, system) = case.tracks();
    // Never mixed, and the last frame after SIGTERM is there.
    assert_eq!(
        (runs(&mic), runs(&system)),
        (vec![101, 151], vec![102, 152])
    );
    assert_eq!(mic.len(), system.len());
    assert!((0.5..1.5).contains(&seconds(&mic)), "{}", seconds(&mic));
    assert!((600..1_600).contains(&end.duration_ms), "{end:?}");
    let wall = end.ended_at - end.started_at;
    assert!((wall - end.duration_ms).abs() < 20, "{end:?}");
    let journal = case.journal();
    assert_eq!(journal["sharedClock"], true);
    assert_eq!(journal["micT0"], journal["systemT0"]);
    assert_eq!(journal["syncMarkers"][0]["wallclockMs"], 1000.0);
    assert_eq!(
        (journal["meetingId"].as_str(), case.reasons()),
        (Some("m1"), vec!["start".into()])
    );
    assert_eq!(case.calls(), ["--mic default"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_holds_no_sound() {
    let case = Case::new(&["good"]);
    let recorder = case.start().await;
    ms(300).await;
    recorder.pause().await.unwrap();
    recorder.pause().await.unwrap(); // a second one changes nothing
    let paused = recorder.state().borrow().clone();
    assert!(paused.paused_at.is_some() && paused.mic == 0.0);
    let (before, _) = (fs::metadata(case.folder().join(MIC)).unwrap().len(), ());
    ms(700).await;
    assert_eq!(fs::metadata(case.folder().join(MIC)).unwrap().len(), before);
    recorder.resume().await.unwrap();
    recorder.resume().await.unwrap();
    let resumed = recorder.state().borrow().clone();
    assert!(resumed.paused_at.is_none());
    assert!(
        resumed.started_at - paused.started_at >= 700,
        "the clock goes on from where it was"
    );
    recorder.woke();
    ms(300).await;
    let end = recorder.stop().await;
    good(&end);
    let (mic, system) = case.tracks();
    assert_eq!(
        (runs(&mic), runs(&system)),
        (vec![101, 151, 201, 251], vec![102, 152, 202, 252])
    );
    assert_eq!(mic.len(), system.len());
    let wall = end.ended_at - end.started_at;
    assert!(
        end.duration_ms >= 600 && end.duration_ms <= wall - 700,
        "{end:?}"
    );
    assert_eq!(case.reasons(), ["start", "pause", "resume", "resume"]);
    assert_eq!(case.calls().len(), 2, "the microphone was closed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_in_a_pause_and_a_resume_that_fails() {
    let case = Case::new(&["good", "fault 0 ERR_START 5", "good"]);
    let recorder = case.start().await;
    ms(200).await;
    recorder.pause().await.unwrap();
    assert!(matches!(recorder.resume().await, Err(Error::Helper(_))));
    assert!(
        recorder.state().borrow().paused_at.is_some(),
        "still paused"
    );
    recorder.resume().await.unwrap();
    ms(100).await;
    recorder.pause().await.unwrap();
    ms(500).await;
    let end = recorder.stop().await;
    good(&end);
    assert!(
        end.duration_ms < end.ended_at - end.started_at - 500,
        "{end:?}"
    );
    assert_eq!(runs(&case.tracks().0), [101, 151, 301, 351]);
}

/// The helper dies three times, each time in another way. The recording goes on, and the lost time is
/// silence in both tracks.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_fails_starts_again() {
    for fault in ["crash 10", "fault 10 ERR_FORMAT_UNSTABLE", "garbage 10"] {
        let case = Case::new(&[fault, "crash 0", "good"]);
        let recorder = case.start().await;
        ms(2_000).await;
        let end = recorder.stop().await;
        let words = end.fault.as_deref().unwrap_or_default();
        assert!(
            !end.failed && words.starts_with("The recorder stopped for a moment"),
            "{fault}: {end:?}"
        );
        let (mic, system) = case.tracks();
        assert_eq!(runs(&mic), [101, 0, 301, 351], "{fault}");
        assert_eq!(runs(&system), [102, 0, 302, 352], "{fault}");
        assert_eq!(mic.len(), system.len(), "{fault}");
        // The third start comes a second after the second one.
        let silence = mic.iter().filter(|s| **s == 0).count() as f64 / 16_000.0;
        assert!((0.9..2.0).contains(&silence), "{silence}");
        let all = seconds(&mic) - end.duration_ms as f64 / 1000.0;
        assert!(
            all.abs() < 0.4,
            "{fault}: the text stays at its time, {all}"
        );
        assert_eq!(case.reasons(), ["start", "fallback"], "{fault}");
    }
}

/// The silence after a fault does not hold the pause before it.
#[tokio::test(flavor = "multi_thread")]
async fn a_fault_after_a_pause() {
    let case = Case::new(&["good", "crash 10", "crash 0", "good"]);
    let recorder = case.start().await;
    ms(200).await;
    recorder.pause().await.unwrap();
    ms(1_500).await;
    recorder.resume().await.unwrap();
    ms(2_000).await;
    let end = recorder.stop().await;
    let (mic, system) = case.tracks();
    assert_eq!(runs(&mic), [101, 151, 201, 0, 401, 451]);
    assert_eq!(mic.len(), system.len());
    let all = seconds(&mic) - end.duration_ms as f64 / 1000.0;
    assert!(all.abs() < 0.4, "{all}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_always_fails_ends_the_recording() {
    let case = Case::new(&["crash 5"]);
    let recorder = case.start().await;
    let end = tokio::time::timeout(Duration::from_secs(20), recorder.ended()).await;
    let end = end.expect("it does not start again without end");
    assert!(end.failed && end.fault.is_some());
    assert_eq!(case.calls().len(), 4);
    // The first new start is at once, so it needs no silence.
    let sound: Vec<i16> = runs(&case.tracks().0);
    let sound: Vec<i16> = sound.into_iter().filter(|s| *s != 0).collect();
    assert_eq!(sound, [101, 201, 301, 401], "all is saved");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_the_helper_starts_again() {
    let case = Case::new(&["crash 5", "mute"]);
    let recorder = case.start().await;
    ms(500).await;
    assert!(matches!(recorder.pause().await, Err(Error::Helper(_))));
    let began = Instant::now();
    let end = recorder.stop().await;
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "{:?}",
        began.elapsed()
    );
    assert!(!end.failed);
    assert_eq!(runs(&case.tracks().0), [101]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_microphone_that_goes_away() {
    let case = Case::new(&["lost 10"]);
    let recorder = case.start().await;
    let mut state = recorder.state();
    state.wait_for(|s| s.mic_lost).await.unwrap();
    ms(500).await;
    recorder.pause().await.unwrap();
    let end = recorder.stop().await;
    assert!(!end.failed && end.fault.is_some());
    let (mic, system) = case.tracks();
    assert!(
        mic.len() == system.len() && runs(&mic).contains(&0),
        "a pause makes them equal"
    );
    assert_eq!(case.calls().len(), 1, "it goes on");
}

#[tokio::test(flavor = "multi_thread")]
async fn starts_that_fail() {
    for (mode, no_mic) in [
        ("fault 0 ERR_MIC_NOT_FOUND x", true),
        ("fault 0 ERR_TAP_CREATE 1", false),
        ("crash 0", false),
    ] {
        let case = Case::new(&[mode]);
        let mut setup = case.setup();
        setup.mic = Mic::Name("My Mic".into());
        let error = begin(setup).await.err().expect(mode);
        assert_eq!(matches!(error, Error::NoMic), no_mic, "{error}");
        assert_eq!(case.calls(), ["--mic-name My Mic"]);
        assert_eq!(
            fs::read_dir(case.folder()).unwrap().count(),
            2,
            "only the two files that were there before"
        );
    }
    let case = Case::new(&["good"]);
    let mut setup = case.setup();
    setup.helper = "/nowhere".into();
    assert!(matches!(begin(setup).await, Err(Error::Helper(_))));
    // A folder with a recording: it stays as it is.
    fs::write(case.folder().join(MIC), "old").unwrap();
    assert!(matches!(begin(case.setup()).await, Err(Error::File(_))));
    assert_eq!(fs::read(case.folder().join(MIC)).unwrap(), b"old");
}

/// macOS asks the person for the microphone, and the helper says nothing until the answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_says_nothing() {
    let case = Case::new(&["mute"]);
    let began = Instant::now();
    let recorder = case.start().await;
    assert!((4..8).contains(&began.elapsed().as_secs()));
    good(&recorder.stop().await);
    assert!(case.tracks().0.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_does_not_end() {
    let case = Case::new(&["stubborn"]);
    let recorder = case.start().await;
    ms(100).await;
    let began = Instant::now();
    good(&recorder.stop().await);
    assert!(
        (3..8).contains(&began.elapsed().as_secs()),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(runs(&case.tracks().0), [101]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_longest_time_counts_without_pauses() {
    let case = Case::new(&["good"]);
    let mut setup = case.setup();
    setup.longest = Duration::from_millis(1_500);
    let recorder = begin(setup).await.unwrap();
    ms(1_000).await;
    recorder.pause().await.unwrap();
    ms(1_000).await;
    recorder.resume().await.unwrap();
    let end = tokio::time::timeout(Duration::from_secs(5), recorder.ended()).await;
    let end = end.expect("it ends by itself");
    good(&end);
    assert!((1_500..2_200).contains(&end.duration_ms), "{end:?}");
}

/// Nobody holds the recorder any more, for example after a fault in the app.
#[tokio::test(flavor = "multi_thread")]
async fn a_recorder_that_goes_away_saves_all() {
    let case = Case::new(&["good"]);
    let recorder = case.start().await;
    let mut state = recorder.state();
    ms(300).await;
    drop(recorder);
    while state.changed().await.is_ok() {}
    assert_eq!(runs(&case.tracks().0), [101, 151]);
}
