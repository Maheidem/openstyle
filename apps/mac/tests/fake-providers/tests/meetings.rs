//! Meetings through the API that Swift uses, with false helpers: the recording, the import, the calendar,
//! and the start after a crash. All names are fictional.

mod common;

use openstyle_core::*;
use openstyle_meetings::tracks;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Option<String> {
        None
    }
    fn set(&self, _: String, _: Option<String>) {}
}

#[derive(Default)]
struct Heard(Mutex<Vec<RecordingState>>, Mutex<Vec<Meeting>>);
impl MeetingListener for Heard {
    fn changed(&self, state: RecordingState) {
        self.0.lock().unwrap().push(state);
    }
    fn ended(&self, meeting: Meeting) {
        self.1.lock().unwrap().push(meeting);
    }
}

struct Case(tempfile::TempDir);

const MAC: &str = "Mac microphone";

impl Case {
    fn new() -> Self {
        let case = Self(tempfile::tempdir().unwrap());
        for name in ["macos-meeting-capture", "macos-calendar", "ffmpeg"] {
            std::os::unix::fs::symlink(common::PROGRAM, case.path(name)).unwrap();
        }
        case.devices(MAC, "Mac speaker");
        case
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    fn put(&self, name: &str, text: impl AsRef<[u8]>) {
        fs::write(self.path(name), text).unwrap();
    }
    fn devices(&self, mic: &str, speaker: &str) {
        let device =
            |name: &str| json!({ "uid": format!("uid {name}"), "name": name, "transport": "bltn" });
        let list = json!({ "defaultInput": format!("uid {mic}"), "defaultOutput": format!("uid {speaker}"), "inputs": [device(mic), device("Other")], "outputs": [device(speaker)] });
        self.put("devices", list.to_string());
    }
    fn data(&self) -> PathBuf {
        self.path("data")
    }
    fn open(&self) -> Arc<OpenstyleCore> {
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        let text = |path: PathBuf| path.to_string_lossy().into_owned();
        let programs = Programs {
            helpers: Some(text(self.0.path().into())),
            ffmpeg: Some(text(self.path("ffmpeg"))),
            hf_home: Some(text(self.path("models"))),
            ..Programs::default()
        };
        OpenstyleCore::new(
            text(self.data()),
            vec0.into(),
            programs,
            Arc::new(NoSecrets),
        )
        .unwrap()
    }
    fn calls(&self, name: &str) -> Vec<String> {
        let calls = fs::read_to_string(self.path(name)).unwrap_or_default();
        calls.lines().map(Into::into).collect()
    }
    fn sql(&self, sql: &str) {
        let file = self.data().join("openstyle-native.sqlite");
        let sql = format!("PRAGMA trusted_schema = ON; PRAGMA foreign_keys = ON; {sql}");
        let done = Command::new("/usr/bin/sqlite3").arg(file).arg(sql).status();
        assert!(done.unwrap().success());
    }
    fn folders(&self) -> Vec<String> {
        let all = fs::read_dir(self.data().join("meetings"))
            .into_iter()
            .flatten();
        all.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }
    fn sound(&self, id: &str, name: &str) -> PathBuf {
        self.data().join("meetings").join(id).join(name)
    }
}

async fn start(
    core: &Arc<OpenstyleCore>,
    options: MeetingOptions,
) -> (Arc<MeetingRecording>, Arc<Heard>) {
    let heard = Arc::new(Heard::default());
    match core.start_meeting(options, heard.clone()).await.unwrap() {
        MeetingStart::Started { recording } => (recording, heard),
        MeetingStart::DevicesChanged { devices } => panic!("{devices:?}"),
    }
}

fn ms(ms: u64) -> tokio::time::Sleep {
    tokio::time::sleep(Duration::from_millis(ms))
}

fn wav(rate: u32, samples: usize) -> Vec<u8> {
    let size = samples as u32 * 2;
    let numbers = [
        &(size + 36).to_le_bytes()[..],
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
        &rate.to_le_bytes(),
        &(rate * 2).to_le_bytes(),
        &2u16.to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &size.to_le_bytes(),
    ]
    .concat();
    let sound: Vec<u8> = (0..samples)
        .flat_map(|n| ((n % 900) as i16).to_le_bytes())
        .collect();
    [b"RIFF".to_vec(), numbers, sound].concat()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_from_the_start_to_the_list() {
    let case = Case::new();
    let core = case.open();
    case.sql("INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('f1', 'Work', 1, 1)");
    let options = MeetingOptions {
        title: Some(" Planning ".into()),
        folder: Some("f1".into()),
        ..MeetingOptions::default()
    };
    let (recording, heard) = start(&core, options.clone()).await;
    let running = core.meeting(recording.id()).unwrap();
    assert_eq!(
        (running.state, running.duration_ms),
        (MeetingState::Recording, None)
    );
    // Only one at a time.
    let second = core
        .start_meeting(options, Arc::new(Heard::default()))
        .await;
    assert!(matches!(second, Err(CoreError::Invalid { .. })));
    ms(200).await;
    recording.pause().await.unwrap();
    ms(200).await;
    assert!(heard.0.lock().unwrap().last().unwrap().paused_at.is_some());
    ms(400).await;
    recording.resume().await.unwrap();
    recording.woke();
    ms(200).await;
    let meeting = recording.stop().await.unwrap();
    assert_eq!(recording.stop().await.unwrap(), meeting);
    assert_eq!(
        (meeting.title.as_deref(), meeting.folder.as_deref()),
        (Some("Planning"), Some("f1"))
    );
    assert_eq!(
        (meeting.state, meeting.has_audio, &meeting.error),
        (MeetingState::Recorded, true, &None)
    );
    let recorded = meeting.duration_ms.unwrap();
    let wall = meeting.ended_at.unwrap() - meeting.started_at.unwrap();
    assert!(recorded >= 400 && recorded <= wall - 400, "{meeting:?}");
    assert_eq!(
        *heard.1.lock().unwrap(),
        std::slice::from_ref(&meeting),
        "one end"
    );
    let states = heard.0.lock().unwrap().clone();
    assert!(
        states
            .iter()
            .any(|s| s.microphone == 0.25 && s.speaker == 0.5),
        "{states:?}"
    );
    let page = core.meetings(10, 0).unwrap();
    assert_eq!((page.items, page.total), (vec![meeting.clone()], 1));
    for name in ["mic.wav", "system.wav"] {
        let sound = tracks::read(&case.sound(&meeting.id, name)).unwrap();
        assert!(sound.pcm.len() > 4_000);
    }
    assert_eq!(case.calls("calls")[0], format!("--mic-uid uid {MAC}"));
    assert!(
        case.calls("calendar.calls").is_empty(),
        "the calendar is off"
    );
    // The next one can start. It goes on without Swift, and the end of the app saves it.
    let (next, _) = start(&core, MeetingOptions::default()).await;
    let id = next.id();
    drop(next);
    ms(200).await;
    let own = core.clone();
    tokio::task::spawn_blocking(move || own.stop())
        .await
        .unwrap();
    assert_eq!(core.meeting(id).unwrap().state, MeetingState::Recorded);
    let late = core
        .start_meeting(MeetingOptions::default(), Arc::new(Heard::default()))
        .await;
    assert!(matches!(late, Err(CoreError::Cancelled)));
}

#[tokio::test(flavor = "multi_thread")]
async fn other_devices_need_a_yes() {
    let case = Case::new();
    let core = case.open();
    let first = core.meeting_devices(None).await.unwrap().unwrap();
    assert_eq!(
        (first.microphone.as_deref(), first.changed),
        (Some(MAC), false)
    );
    start(&core, MeetingOptions::default())
        .await
        .0
        .stop()
        .await
        .unwrap();
    case.devices("USB", "Headset");
    let answer = core
        .start_meeting(MeetingOptions::default(), Arc::new(Heard::default()))
        .await;
    let Ok(MeetingStart::DevicesChanged { devices }) = answer else {
        panic!("it must ask")
    };
    assert_eq!(
        (devices.microphone.as_deref(), devices.speaker.as_deref()),
        (Some("USB"), Some("Headset"))
    );
    assert_eq!(
        (
            devices.last_microphone.as_deref(),
            devices.last_speaker.as_deref()
        ),
        (Some(MAC), Some("Mac speaker"))
    );
    assert_eq!(core.meetings(9, 0).unwrap().total, 1, "nothing records");
    // They change again before the answer: the old yes does not count.
    let yes = |key: &str| MeetingOptions {
        confirmed: Some(key.into()),
        ..MeetingOptions::default()
    };
    case.devices("USB", "Mac speaker");
    let old = core
        .start_meeting(yes(&devices.key), Arc::new(Heard::default()))
        .await;
    let Ok(MeetingStart::DevicesChanged { devices }) = old else {
        panic!("it must ask again")
    };
    start(&core, yes(&devices.key))
        .await
        .0
        .stop()
        .await
        .unwrap();
    // Now these are the known ones.
    let options = MeetingOptions {
        microphone: Some("USB".into()),
        ..MeetingOptions::default()
    };
    start(&core, options).await.0.stop().await.unwrap();
    // No list: the start works, and the helper looks for the microphone.
    fs::remove_file(case.path("devices")).unwrap();
    assert_eq!(core.meeting_devices(None).await.unwrap(), None);
    let options = MeetingOptions {
        microphone: Some("Other".into()),
        ..MeetingOptions::default()
    };
    start(&core, options).await.0.stop().await.unwrap();
    assert_eq!(case.calls("calls").last().unwrap(), "--mic-name Other");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_fails_leaves_nothing() {
    let case = Case::new();
    let core = case.open();
    case.put("capture", "fault 0 ERR_MIC_NOT_AVAILABLE");
    let fails = async |options: MeetingOptions| {
        core.start_meeting(options, Arc::new(Heard::default()))
            .await
            .err()
            .unwrap()
    };
    assert!(matches!(
        fails(MeetingOptions::default()).await,
        CoreError::Setup { .. }
    ));
    case.put("capture", "good");
    let gone = MeetingOptions {
        folder: Some("gone".into()),
        ..MeetingOptions::default()
    };
    assert!(matches!(fails(gone).await, CoreError::Invalid { .. }));
    assert_eq!(
        (core.meetings(9, 0).unwrap().total, case.folders().len()),
        (0, 0)
    );
    start(&core, MeetingOptions::default())
        .await
        .0
        .stop()
        .await
        .unwrap();
}

/// The helper dies for good: the meeting ends by itself, and the next one can start.
#[tokio::test(flavor = "multi_thread")]
async fn a_recording_that_ends_by_itself() {
    let case = Case::new();
    let core = case.open();
    case.put("capture", "crash 5");
    let (recording, heard) = start(&core, MeetingOptions::default()).await;
    let began = Instant::now();
    while heard.1.lock().unwrap().is_empty() && began.elapsed() < Duration::from_secs(20) {
        ms(20).await;
    }
    let meeting = heard.1.lock().unwrap()[0].clone();
    assert_eq!(
        (meeting.state, meeting.has_audio),
        (MeetingState::Failed, true)
    );
    assert!(meeting.error.is_some());
    assert_eq!(recording.stop().await.unwrap(), meeting);
    case.put("capture", "good");
    start(&core, MeetingOptions::default())
        .await
        .0
        .stop()
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_event_of_now() {
    let case = Case::new();
    let core = case.open();
    let now = tracks::now_ms();
    let iso = openstyle_meetings::calendar::iso;
    let event = |id: &str, from: i64, to: i64| json!({ "id": id, "title": id, "start": iso(now + from * 60_000), "end": iso(now + to * 60_000), "isAllDay": id == "holiday", "meetingUrl": "https://meet.google.com/x", "attendees": [{ "name": "Ana Lima", "email": "ana@acme.com", "isOrganizer": true }] });
    let answer = |status: &str| {
        json!({ "status": status, "events": [event("later", 60, 90), event("holiday", -60, 60), event("Weekly", -5, 25)] }).to_string()
    };
    case.put("calendar", answer("fullAccess"));
    assert!(core.calendar_events(0, 9).await.is_empty());
    assert!(
        case.calls("calendar.calls").is_empty(),
        "off: the helper does not even start"
    );
    core.set_setting("calendar_enabled".into(), Some("true".into()))
        .unwrap();
    let events = core.calendar_events(now, now + 1).await;
    let names: Vec<_> = events.iter().map(|e| &*e.title).collect();
    assert_eq!(names, ["Weekly", "later"]);
    assert_eq!(
        case.calls("calendar.calls")[0],
        format!("events --from {} --to {}", iso(now), iso(now + 1))
    );

    let meeting = start(&core, MeetingOptions::default())
        .await
        .0
        .stop()
        .await
        .unwrap();
    assert_eq!(meeting.title.as_deref(), Some("Weekly"));
    assert_eq!(meeting.event.as_ref(), Some(&events[0]));
    // The choice of the person comes first.
    let own = MeetingOptions {
        event: Some(events[1].clone()),
        ..MeetingOptions::default()
    };
    let meeting = start(&core, own).await.0.stop().await.unwrap();
    assert_eq!(meeting.title.as_deref(), Some("later"));

    for (status, access) in [
        ("fullAccess", CalendarAccess::Allowed),
        ("notDetermined", CalendarAccess::NotAsked),
        ("denied", CalendarAccess::Refused),
        ("writeOnly", CalendarAccess::Refused),
    ] {
        case.put("calendar", answer(status));
        assert_eq!(core.calendar_access(false).await, Some(access));
    }
    assert_eq!(
        core.calendar_access(true).await,
        Some(CalendarAccess::Refused)
    );
    let calls = case.calls("calendar.calls");
    assert_eq!(
        calls.iter().filter(|c| *c == "request").count(),
        1,
        "only a yes of the person asks macOS"
    );
    assert!(core.calendar_events(now, now + 1).await.is_empty());
    // A calendar that does not answer never stops a recording.
    fs::remove_file(case.path("calendar")).unwrap();
    let began = Instant::now();
    let meeting = start(&core, MeetingOptions::default())
        .await
        .0
        .stop()
        .await
        .unwrap();
    assert!(meeting.event.is_none() && began.elapsed() < Duration::from_millis(2_700));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import() {
    let case = Case::new();
    let core = case.open();
    case.put("sound", wav(16_000, 24_000));
    case.put("Team call.M4A", "not a real one");
    case.put("plain.wav", wav(16_000, 8_000));
    case.put("cd.wav", wav(44_100, 9_000));
    let import = |name: &str, options: MeetingOptions| {
        core.import_meeting(case.path(name).to_string_lossy().into_owned(), options)
    };
    let before = tracks::now_ms();
    let meeting = import("Team call.M4A", MeetingOptions::default())
        .await
        .unwrap();
    assert_eq!(
        (meeting.title.as_deref(), meeting.state, meeting.duration_ms),
        (Some("Team call"), MeetingState::Recorded, Some(1_500))
    );
    assert!(meeting.started_at.unwrap() >= before);
    assert_eq!(
        meeting.ended_at.unwrap() - meeting.started_at.unwrap(),
        1_500
    );
    let files: Vec<_> = fs::read_dir(case.data().join("meetings").join(&meeting.id))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(files, ["system.wav"], "no microphone, and no half file");
    let call = case.calls("ffmpeg.calls");
    let from = format!("file:{}", case.path("Team call.M4A").display());
    assert_eq!(call[4..8], ["-i", &from, "-map", "0:a:0"]);
    assert!(
        case.path("Team call.M4A").exists(),
        "the file of the person stays"
    );
    // 16 kHz already: no program runs, and the sound is the same.
    fs::remove_file(case.path("ffmpeg.calls")).unwrap();
    let options = MeetingOptions {
        title: Some("Mine".into()),
        started_at: Some(5_000),
        ..MeetingOptions::default()
    };
    let plain = import("plain.wav", options).await.unwrap();
    assert_eq!(
        (plain.title.as_deref(), plain.started_at, plain.ended_at),
        (Some("Mine"), Some(5_000), Some(5_500))
    );
    assert!(case.calls("ffmpeg.calls").is_empty());
    assert_eq!(
        fs::read(case.sound(&plain.id, "system.wav")).unwrap(),
        wav(16_000, 8_000)
    );
    import("cd.wav", MeetingOptions::default()).await.unwrap();
    assert!(!case.calls("ffmpeg.calls").is_empty(), "another rate");

    // What fails leaves nothing.
    let count = case.folders().len();
    for (name, body) in [("a.txt", &b"x"[..]), ("a", b"x"), ("empty.mp3", b"")] {
        case.put(name, body);
        assert!(
            matches!(
                import(name, MeetingOptions::default()).await,
                Err(CoreError::Invalid { .. })
            ),
            "{name}"
        );
    }
    assert!(
        import("missing.mp3", MeetingOptions::default())
            .await
            .is_err()
    );
    let large = fs::File::create(case.path("large.mp3")).unwrap();
    large.set_len((1 << 30) + 1).unwrap(); // it takes no space on the disk
    assert!(
        import("large.mp3", MeetingOptions::default())
            .await
            .is_err()
    );
    let folder = MeetingOptions {
        folder: Some("gone".into()),
        ..MeetingOptions::default()
    };
    assert!(import("cd.wav", folder).await.is_err());
    for bad in [&b"noise"[..], &wav(16_000, 0), &wav(8_000, 900)] {
        case.put("sound", bad);
        assert!(import("cd.wav", MeetingOptions::default()).await.is_err());
    }
    case.put("ffmpeg.mode", "fail");
    assert!(import("cd.wav", MeetingOptions::default()).await.is_err());
    // The person cancels.
    case.put("ffmpeg.mode", "wait");
    let cancelled = tokio::time::timeout(
        Duration::from_millis(700),
        import("cd.wav", MeetingOptions::default()),
    )
    .await;
    assert!(cancelled.is_err());
    ms(300).await;
    let id = &case.calls("ffmpeg.pid")[0];
    let alive = Command::new("/bin/kill")
        .args(["-0", id])
        .stderr(std::process::Stdio::null())
        .status();
    assert!(!alive.unwrap().success(), "the program ends too");
    assert_eq!(
        (case.folders().len(), core.meetings(99, 0).unwrap().total),
        (count, 3)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_start_after_a_crash() {
    let case = Case::new();
    drop(case.open());
    let meetings = case.data().join("meetings");
    let other = case.path("other-app");
    let add = |id: &str, state: &str, folder: &Path, days: i64| {
        fs::create_dir_all(folder).unwrap();
        let mut sound = wav(16_000, 16_000);
        sound[40..44].fill(0); // as the recorder leaves it in a crash
        fs::write(folder.join("system.wav"), sound).unwrap();
        fs::write(folder.join("sync.json"), "{}").unwrap();
        case.sql(&format!("INSERT INTO meetings (id, status, audio_dir, created_at) VALUES ('{id}', '{state}', '{}', (unixepoch() - {days} * 86400) * 1000)", folder.display()));
    };
    add("crash", "recording", &meetings.join("crash"), 0);
    add("work", "transcribing", &meetings.join("work"), 0);
    add("old", "recorded", &meetings.join("old"), 40);
    // Rows of a copied database: their sound belongs to another app.
    add("foreign", "recording", &other.join("foreign"), 0);
    add("foreign-old", "recorded", &other.join("foreign-old"), 40);
    add(
        "trick",
        "recorded",
        &meetings.join("../../other-app/trick"),
        40,
    );
    // Another copy of the app records now.
    add("live", "recording", &meetings.join("live"), 0);
    let mic = tracks::Track::create(&meetings.join("live").join("mic.wav")).unwrap();

    let core = case.open();
    let state = |id: &str| core.meeting(id.into()).unwrap();
    assert_eq!(
        (state("crash").state, state("crash").duration_ms),
        (MeetingState::Interrupted, Some(1_000))
    );
    assert_eq!(
        tracks::read(&meetings.join("crash/system.wav"))
            .unwrap()
            .pcm
            .len(),
        16_000
    );
    assert_eq!(state("work").state, MeetingState::Failed);
    assert_eq!(state("live").state, MeetingState::Recording);
    assert!(!state("old").has_audio && !meetings.join("old/system.wav").exists());
    assert!(meetings.join("old/sync.json").exists(), "only the sound");
    assert_eq!(state("foreign").state, MeetingState::Interrupted);
    for name in ["foreign", "foreign-old", "trick"] {
        assert!(state(name).has_audio, "{name}");
        let sound = fs::read(other.join(name).join("system.wav")).unwrap();
        assert_eq!(sound[40..44], [0; 4], "{name}: nothing changed it");
    }
    drop((core, mic));
    assert_eq!(
        case.open().meeting("live".into()).unwrap().state,
        MeetingState::Interrupted
    );
}

/// The real program of the Electron app (`pnpm --filter @openstyle/electron download:ffmpeg`).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "it needs the real ffmpeg"]
async fn a_real_ffmpeg() {
    let case = Case::new();
    let real = std::env::var("OPENSTYLE_FFMPEG").expect("OPENSTYLE_FFMPEG=<program>");
    fs::remove_file(case.path("ffmpeg")).unwrap();
    std::os::unix::fs::symlink(&real, case.path("ffmpeg")).unwrap();
    let core = case.open();
    case.put("cd.wav", wav(44_100, 88_200));
    let make = |name: &str, args: &[&str]| {
        let done = Command::new("/usr/bin/afconvert")
            .arg(case.path("cd.wav"))
            .args(args)
            .arg(case.path(name))
            .status();
        assert!(done.unwrap().success(), "{name}");
    };
    make("a: -b?.m4a", &["-f", "m4af", "-d", "aac"]);
    make("c.flac", &["-f", "flac", "-d", "flac"]);
    for name in ["cd.wav", "a: -b?.m4a", "c.flac"] {
        let file = case.path(name).to_string_lossy().into_owned();
        let meeting = core
            .import_meeting(file, MeetingOptions::default())
            .await
            .unwrap();
        let sound = tracks::open(&case.sound(&meeting.id, "system.wav")).unwrap();
        assert!(sound.plain, "{name}");
        assert!(
            (1_950..2_150).contains(&meeting.duration_ms.unwrap()),
            "{name}: {meeting:?}"
        );
    }
    case.put("broken.mp3", "no sound");
    let broken = case.path("broken.mp3").to_string_lossy().into_owned();
    assert!(
        core.import_meeting(broken, MeetingOptions::default())
            .await
            .is_err()
    );
}

/// The real helper reads the list of the devices. It opens none of them, and the test prints no name.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "it needs the real helper"]
async fn a_real_list_of_devices() {
    let case = Case::new();
    let real = std::env::var("OPENSTYLE_CAPTURE").expect("OPENSTYLE_CAPTURE=<program>");
    fs::remove_file(case.path("macos-meeting-capture")).unwrap();
    std::os::unix::fs::symlink(&real, case.path("macos-meeting-capture")).unwrap();
    let devices = case.open().meeting_devices(None).await.unwrap();
    let devices = devices.expect("a list");
    assert!(devices.speaker.is_some() && !devices.changed);
}
