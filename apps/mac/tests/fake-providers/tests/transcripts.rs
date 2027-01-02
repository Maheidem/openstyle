//! The transcription of a meeting through the API that Swift uses. The first test compares all rows with
//! those of the real job of the Electron app. All names are fictional.

mod common;

use common::Fake;
use openstyle_core::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

struct Case {
    dir: tempfile::TempDir,
    fake: Fake,
    core: Arc<OpenstyleCore>,
    server: String,
}

impl Case {
    fn new() -> Self {
        Self::with(false)
    }
    /// `mlx`: this build can run the local models, so also the aligner.
    fn with(mlx: bool) -> Self {
        let (dir, fake) = (tempfile::tempdir().unwrap(), Fake::start());
        for name in [
            "fluidaudio-diarize",
            "macos-meeting-capture",
            "coreml-asr",
            "mlx",
        ] {
            std::os::unix::fs::symlink(common::PROGRAM, dir.path().join(name)).unwrap();
        }
        fs::create_dir_all(dir.path().join("models/silero-vad")).unwrap();
        let text = |path: PathBuf| path.to_string_lossy().into_owned();
        let programs = Programs {
            helpers: Some(text(dir.path().into())),
            voice_models: Some(text(dir.path().join("models"))),
            mlx_worker: mlx.then(|| text(dir.path().join("mlx"))),
            whisper_server: Some(common::PROGRAM.into()),
            whisper_models: Some(text(dir.path().join("whisper"))),
            hf_home: Some(text(dir.path().join("hf"))),
            coreml_worker: Some(text(dir.path().join("coreml-asr"))),
            coreml_models: Some(text(dir.path().join("coreml"))),
            false_cloud: Some(format!("{}/v1", fake.url)),
            ..Programs::default()
        };
        let vec0 = format!("{ROOT}/../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
        let core = OpenstyleCore::new(
            text(dir.path().join("data")),
            vec0,
            programs,
            Arc::new(NoSecrets),
        )
        .unwrap();
        let server = core.add_server(fake.url.clone(), None).unwrap();
        let case = Self {
            dir,
            fake,
            core,
            server,
        };
        case.model("sizes");
        case
    }
    fn model(&self, name: &str) {
        let model = ModelChoice {
            provider: "server".into(),
            id: self.model_id(name),
            name: name.into(),
        };
        self.core
            .set_default_model(ModelKind::Voice, model)
            .unwrap();
    }
    fn model_id(&self, name: &str) -> String {
        format!("server/{}/{name}", self.server)
    }
    /// The place of a model from Hugging Face.
    fn hub(&self, repo: &str) -> PathBuf {
        let name = format!("hf/hub/models--{}", repo.replace('/', "--"));
        self.dir.path().join(name)
    }
    fn install(&self, repo: &str) {
        let version = self.hub(repo).join("snapshots/a");
        fs::create_dir_all(&version).unwrap();
        fs::write(version.join("model.safetensors"), "x").unwrap();
    }
    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    fn folder(&self, id: &str) -> PathBuf {
        self.data().join("meetings").join(id)
    }
    fn put(&self, name: &str, text: Option<&str>) {
        let file = self.dir.path().join(name);
        match text {
            Some(text) => fs::write(file, text).unwrap(),
            None => _ = fs::remove_file(file),
        }
    }
    /// How many of the helpers still run.
    fn alive(&self) -> usize {
        let ids = fs::read_to_string(self.dir.path().join("pids")).unwrap_or_default();
        let runs = |id: &&str| {
            let mut kill = Command::new("/bin/kill");
            kill.args(["-0", *id])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        ids.lines().filter(runs).count()
    }
    async fn until(&self, what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(5), "{what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    fn page(&self, id: &str) -> String {
        fs::read_to_string(self.folder(id).join("transcript.md")).unwrap_or_default()
    }
    fn calls(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.dir.path().join("diarize.calls")).unwrap_or_default();
        calls.lines().map(Into::into).collect()
    }
    /// A meeting with its sound, as the recorder leaves it.
    fn meeting(&self, id: &str, mic: &[i16], system: &[i16]) {
        let folder = self.folder(id);
        fs::create_dir_all(&folder).unwrap();
        for (name, sound) in [("mic.wav", mic), ("system.wav", system)] {
            if !sound.is_empty() {
                fs::write(folder.join(name), wav(sound)).unwrap();
            }
        }
        let ms = mic.len().max(system.len()) / 16;
        sql(
            &self.data(),
            &format!(
                "INSERT INTO meetings (id, status, audio_dir, duration_ms, created_at) VALUES ('{id}', 'recorded', '{}', {ms}, unixepoch() * 1000)",
                folder.display()
            ),
        );
    }
    /// The Electron app gets a copy of all, with its own paths.
    fn theirs(&self) -> PathBuf {
        let theirs = self.dir.path().join("theirs");
        common::copy(&self.data(), &theirs);
        sql(
            &theirs,
            &format!(
                "UPDATE meetings SET audio_dir = replace(audio_dir, '{}', '{}')",
                self.data().display(),
                theirs.display()
            ),
        );
        theirs
    }
    async fn wait(&self, id: &str) -> Vec<MeetingJob> {
        let (began, mut seen) = (Instant::now(), vec![]);
        while let Some(job) = self.core.meeting_job(id.into()) {
            assert!(began.elapsed() < Duration::from_secs(60), "{job:?}");
            if seen.last() != Some(&job) {
                seen.push(job);
            }
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
        seen
    }
    async fn run(&self, id: &str) -> Vec<MeetingJob> {
        self.core.transcribe_meeting(id.into()).unwrap();
        self.wait(id).await
    }
    fn state(&self, id: &str) -> (MeetingState, Option<String>) {
        let meeting = self.core.meeting(id.into()).unwrap();
        (meeting.state, meeting.error)
    }
    fn transcript(&self, id: &str) -> Transcript {
        self.core.transcript(id.into()).unwrap()
    }
}

fn sql(data: &Path, sql: &str) -> String {
    sqlite("-json", data, sql)
}

/// `form`: `-json`, or `-quote` for rows with a voice. The JSON of an older macOS has the bytes of a voice as they are,
/// and that is no text.
fn sqlite(form: &str, data: &Path, sql: &str) -> String {
    let file = data.join("openstyle-native.sqlite");
    let sql = format!("PRAGMA trusted_schema = ON; PRAGMA foreign_keys = ON; {sql}");
    let out = Command::new("/usr/bin/sqlite3")
        .args([form, "-cmd", ".timeout 5000"])
        .arg(file)
        .arg(&sql)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{sql} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn wav(sound: &[i16]) -> Vec<u8> {
    let size = sound.len() as u32 * 2;
    let head = [
        b"RIFF",
        &(size + 36).to_le_bytes()[..],
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
        &16_000u32.to_le_bytes(),
        &32_000u32.to_le_bytes(),
        &2u16.to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &size.to_le_bytes(),
    ]
    .concat();
    [head, sound.iter().flat_map(|s| s.to_le_bytes()).collect()].concat()
}

/// Speech and pauses by turns, in milliseconds, with a soft noise under them.
fn talk(parts: &[(u32, u32)], seed: u64) -> Vec<i16> {
    let mut state = seed | 1;
    let mut noise = |loud: i64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state % (2 * loud as u64 + 1)) as i64 - loud) as i16
    };
    let mut out = vec![];
    for (speech, pause) in parts {
        out.extend((0..speech * 16).map(|i| noise(if i / 3_000 % 4 == 3 { 500 } else { 6_000 })));
        out.extend((0..pause * 16).map(|_| noise(25)));
    }
    out
}

fn routes(data: &Path, requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new("node")
        .arg(format!("{ROOT}/tools/electron-db/meeting-rows.mjs"))
        .arg(data.join("openstyle-native.sqlite"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("node");
    let lines: String = requests.iter().map(|r| format!("{r}\n")).collect();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(lines.as_bytes()).unwrap();
    drop(stdin);
    let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    let answers: Vec<Value> = out
        .lines()
        .filter(|l| l.starts_with('['))
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(answers.len(), requests.len(), "{out}");
    for (request, answer) in requests.iter().zip(&answers) {
        assert!(
            [200, 202].contains(&answer[0].as_u64().unwrap()),
            "{request} {answer}"
        );
    }
    answers
}

/// All that a transcription writes, without the times of the rows.
fn state(data: &Path) -> HashMap<String, Value> {
    let tables = [
        (
            "segments",
            "SELECT * FROM meeting_segments ORDER BY meeting_id, source, idx, id",
        ),
        (
            "turns",
            "SELECT * FROM meeting_diarizer_turns ORDER BY meeting_id, idx",
        ),
        (
            "speakers",
            "SELECT meeting_id, speaker_label, display_name, merged_into, confirmed_at IS NULL AS open, auto_assigned, auto_source, auto_confidence, suggested_name, suggested_evidence FROM meeting_speakers ORDER BY 1, 2",
        ),
        (
            "voices",
            "SELECT meeting_id, speaker_label, hex(embedding) AS vector, speech_ms, enrolled_at IS NULL AS new FROM meeting_speaker_embeddings ORDER BY 1, 2",
        ),
        (
            "persons",
            "SELECT display_name, hex(embedding) AS vector, sample_count, total_speech_ms FROM speaker_voiceprints ORDER BY name_norm",
        ),
        (
            "meetings",
            "SELECT id, status, error, stt_provider, stt_model, language, speaker_names_lost, transcript_source FROM meetings ORDER BY id",
        ),
    ];
    let mut all: HashMap<String, Value> = HashMap::new();
    for (name, query) in tables {
        let rows = sql(data, query);
        all.insert(
            name.into(),
            serde_json::from_str(&rows).unwrap_or(json!([])),
        );
    }
    for folder in fs::read_dir(data.join("meetings")).unwrap() {
        let folder = folder.unwrap();
        let text = fs::read_to_string(folder.path().join("transcript.md")).unwrap_or_default();
        all.insert(folder.file_name().to_string_lossy().into(), json!(text));
    }
    all
}

/// The rows of both apps after the same work.
fn same(own: &HashMap<String, Value>, theirs: &HashMap<String, Value>) {
    for name in own.keys() {
        let (a, b) = (&own[name], &theirs[name]);
        if let (Some(a), Some(b)) = (a.as_array(), b.as_array()) {
            for (a, b) in a.iter().zip(b) {
                assert_eq!(a, b, "{name}");
            }
        }
        assert_eq!(a, b, "{name}");
    }
}

/// The numbers of a voice come from its name: "S1" and "A" are the same person, and so on.
fn turns(all: &[(&str, f64, f64)]) -> String {
    let turn = |(who, start, end): &(&str, f64, f64)| json!({ "speakerId": who, "startTimeSeconds": start, "endTimeSeconds": end, "qualityScore": 0.8 });
    let number = |who: &str| match who {
        "S1" | "A" => 0,
        "S2" | "B" => 1,
        "S3" | "C" => 2,
        _ => 3,
    };
    let vector = |who: &str| -> Vec<f64> {
        (0..16)
            .map(|i| {
                if i % 4 == number(who) {
                    1.0
                } else {
                    0.07 * (i % 5) as f64
                }
            })
            .collect()
    };
    let vectors: serde_json::Map<String, Value> = all
        .iter()
        .map(|(who, ..)| (who.to_string(), json!(vector(who))))
        .collect();
    json!({ "segments": all.iter().map(turn).collect::<Vec<_>>(), "embeddings": vectors })
        .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_rows_as_the_electron_app() {
    let case = Case::new();
    case.core.add_vocabulary("Openstyle".into(), None).unwrap();
    case.core.add_vocabulary("Friday".into(), None).unwrap();
    case.core
        .set_setting("languages".into(), Some("[\"pt\",\"en\"]".into()))
        .unwrap();
    // Each meeting has pieces of other lengths, so that some fail, are empty or hold only vocabulary.
    let ids = ["a", "b", "c", "d", "e", "f"];
    for (i, id) in ids.iter().enumerate() {
        let i = i as u32;
        let parts = |seed: u32| -> Vec<(u32, u32)> {
            (0..14)
                .map(|n| {
                    (
                        400 + (n * 1_733 + seed * 577) % 9_000,
                        300 + (n * 2_111 + seed * 991) % 6_500,
                    )
                })
                .collect()
        };
        let mic = talk(&parts(i * 2 + 1), 11 + u64::from(i));
        let system = if *id == "c" {
            vec![]
        } else {
            talk(&parts(i * 2 + 2), 91 + u64::from(i))
        };
        case.meeting(id, if *id == "d" { &[] } else { &mic }, &system);
    }
    let sync = json!({ "sampleRate": 16_000, "micT0": 5_000, "systemT0": 6_200, "sharedClock": false, "syncMarkers": [{ "wallclockMs": 6_200, "totalSamples": 0 }, { "wallclockMs": 36_260, "totalSamples": 480_000 }] });
    fs::write(case.folder("b").join("sync.json"), sync.to_string()).unwrap();
    let first = turns(&[
        ("S1", 0.0, 7.0),
        ("S2", 7.2, 15.0),
        ("S1", 15.1, 15.6),
        ("S3", 16.0, 60.0),
        ("S2", 61.0, 100.0),
        ("S1", 101.0, 140.0),
    ]);
    // The second run finds the same persons with other numbers, but one of them is split.
    let second = turns(&[
        ("A", 0.0, 7.0),
        ("B", 7.2, 15.0),
        ("C", 16.0, 38.0),
        ("D", 38.0, 60.0),
        ("B", 61.0, 100.0),
        ("A", 101.0, 140.0),
    ]);
    let vad = json!(
        (0..30)
            .filter(|n| !(5..12).contains(n)) // nobody speaks from 25 to 60 seconds
            .map(|n| json!({ "startMs": n * 5_000, "endMs": n * 5_000 + 3_900 }))
            .collect::<Vec<_>>()
    )
    .to_string();

    // The Electron app gets a copy of all, with its own paths.
    let theirs = case.theirs();
    let fakes = |voices: Option<&str>, vad: Option<&str>| json!(["", "fakes", { "voices": voices, "vad": vad, "model": case.model_id("sizes"), "language": "pt" }]);
    let mut requests = vec![];
    let job = |requests: &mut Vec<Value>, id: &str| {
        requests.push(json!(["POST", format!("/{id}/transcribe"), null]));
        requests.push(json!(["GET", format!("wait/{id}"), null]));
    };
    let set = |requests: &mut Vec<Value>, voices: Option<&str>, vad: Option<&str>| {
        case.put("voices", voices);
        case.put("vad", vad);
        requests.push(fakes(voices, vad));
    };
    set(&mut requests, Some(&first), Some(&vad));
    for id in ["a", "b", "c", "d"] {
        job(&mut requests, id);
        case.run(id).await;
    }
    // Neither voices nor speech: the helper fails.
    set(&mut requests, None, None);
    job(&mut requests, "e");
    case.run("e").await;
    case.core
        .set_setting("meeting_diarization_enabled".into(), Some("false".into()))
        .unwrap();
    requests.push(json!(["", "fakes", { "voices": null, "vad": null, "model": case.model_id("sizes"), "language": "pt" }]));
    job(&mut requests, "f");
    case.run("f").await;
    case.core
        .set_setting("meeting_diarization_enabled".into(), None)
        .unwrap();
    // Names, and a second run that keeps those that are clear.
    let name = |requests: &mut Vec<Value>, label: &str, body: Value| {
        requests.push(json!(["PATCH", format!("/a/speakers/{label}"), body]))
    };
    for (label, own) in [("1", "Ana"), ("2", "Tom"), ("3", "Zoé")] {
        name(&mut requests, label, json!({ "displayName": own }));
        case.core
            .name_speaker("a".into(), label.into(), Some(format!(" {own} ")))
            .unwrap();
    }
    name(&mut requests, "1", json!({ "mergedInto": "2" }));
    case.core
        .merge_speaker("a".into(), "1".into(), Some("2".into()))
        .unwrap();
    // In another meeting, which has no second run: a voice that points to the first one follows it.
    for (label, into) in [("3", "1"), ("1", "2")] {
        let path = format!("/b/speakers/{label}");
        requests.push(json!(["PATCH", path, { "mergedInto": into }]));
        case.core
            .merge_speaker("b".into(), label.into(), Some(into.into()))
            .unwrap();
    }
    set(&mut requests, Some(&second), Some(&vad));
    job(&mut requests, "a");
    case.run("a").await;
    // The persons of the first meeting speak here too.
    job(&mut requests, "d");
    case.run("d").await;
    // Meetings from before the app looked at voices. A name of the person is not learned yet.
    set(&mut requests, Some(&first), Some(&vad));
    let old = "DELETE FROM meeting_speaker_embeddings WHERE meeting_id IN ('b', 'd', 'f'); DELETE FROM speaker_voiceprints WHERE name_norm = 'tom'; UPDATE meeting_speaker_embeddings SET enrolled_at = NULL; UPDATE meeting_speakers SET display_name = NULL, suggested_name = NULL, auto_source = NULL, auto_confidence = NULL, auto_assigned = 0 WHERE meeting_id = 'd';";
    sql(&case.data(), old);
    requests.push(json!(["", "sql", old]));
    requests.push(json!(["", "scan", null]));
    assert!(case.core.scan_voices().unwrap().runs);
    assert!(case.core.scan_voices().unwrap().runs, "the same one");
    let scan = loop {
        let now = case.core.voice_scan();
        if !now.runs {
            break now;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let answers = routes(&theirs, &requests);
    let their = &answers.last().unwrap()[1];
    assert_eq!(scan.ended, Some(ScanEnd::Done));
    let own = json!([
        scan.total,
        scan.done,
        scan.learned,
        scan.found.named,
        scan.found.asked
    ]);
    // The Electron app also counts a meeting as heard when none of its texts has a voice. It stores nothing for it.
    let names = [
        "totalMeetings",
        "processedMeetings",
        "enrolledVoiceprints",
        "autoMatchedSpeakers",
        "suggestedSpeakers",
    ];
    assert_eq!(own, json!(names.map(|n| &their[n])), "{their}");
    assert!(json!(scan.heard).as_u64() < their["indexedMeetings"].as_u64());
    println!("the scan: {own}");
    assert!(
        scan.heard > 1 && scan.learned > 0 && scan.found.named > 0,
        "{scan:?}"
    );

    let (own, mut theirs) = (state(&case.data()), state(&theirs));
    // The one difference: when the model does not answer the question for the language, the Electron app
    // stores the first language of the person for ever. Here the next run asks again.
    let mut asks_again = 0;
    for (a, b) in own["meetings"]
        .as_array()
        .unwrap()
        .iter()
        .zip(theirs.get_mut("meetings").unwrap().as_array_mut().unwrap())
    {
        if a["language"].is_null() {
            assert_eq!(b["language"].take(), "pt");
            asks_again += 1;
        }
    }
    assert_eq!(asks_again, 1);
    for name in [
        "segments", "turns", "speakers", "meetings", "voices", "persons",
    ] {
        assert!(!own[name].as_array().unwrap().is_empty(), "{name}");
    }
    same(&own, &theirs);
    let found = own["speakers"].as_array().unwrap().iter();
    let found = found.filter(|s| {
        s["meeting_id"] == "d" && s["auto_source"] == "voiceprint"
            || s["suggested_name"].is_string()
    });
    println!("{} persons found in another meeting", found.clone().count());
    assert!(found.count() > 0, "{}", own["speakers"]);
    // The meetings must show each kind of row, or this test proves less than it says.
    let rows = own["segments"].as_array().unwrap();
    let count = |key: &str, value: &str| rows.iter().filter(|r| r[key] == value).count();
    println!(
        "{} rows: {} ok, {} failed, {} empty, {} filtered; voices {} {} {}",
        rows.len(),
        count("status", "ok"),
        count("status", "failed"),
        count("status", "empty"),
        count("status", "filtered"),
        count("speaker_label", "1"),
        count("speaker_label", "2"),
        count("speaker_label", "3")
    );
    for (key, value) in [
        ("status", "ok"),
        ("status", "failed"),
        ("status", "empty"),
        ("status", "filtered"),
        ("speaker_label", "3"),
    ] {
        assert!(count(key, value) > 0, "{value}");
    }
    assert!(
        own["meetings"].to_string().contains("Zoé"),
        "a name that has no place"
    );
}

const VOICES: [(&str, f64, f64); 3] = [("S1", 0.0, 6.0), ("S2", 6.5, 13.0), ("S1", 13.5, 60.0)];

/// Six pieces for each channel, all with a good length for the model `sizes`.
fn sound(seed: u64) -> Vec<i16> {
    talk(&[(6_000, 5_100); 6], seed)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_keeps_what_is_done() {
    let case = Case::new();
    case.model("sizes-300");
    case.meeting("a", &sound(3), &sound(5));
    case.core.transcribe_meeting("a".into()).unwrap();
    // One job for each meeting.
    assert!(
        case.core.transcribe_meeting("a".into()).is_err()
            && case.core.retry_failed("a".into()).is_err()
    );
    assert_eq!(
        case.core.meeting("a".into()).unwrap().state,
        MeetingState::Transcribing
    );
    while case.core.meeting_job("a".into()).unwrap().done < 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(case.core.cancel_meeting_job("a".into()));
    assert!(
        case.core.cancel_meeting_job("a".into()),
        "a second one changes nothing"
    );
    assert!(case.core.meeting_job("a".into()).unwrap().cancelled);
    let last = *case.wait("a").await.last().unwrap();
    assert!(last.done < last.total, "{last:?}");
    assert_eq!(
        case.state("a"),
        (MeetingState::Failed, Some("Cancelled by user".into()))
    );
    let rows = sql(&case.data(), "SELECT id FROM meeting_segments");
    let rows = rows.matches("\"id\"").count() as u32;
    assert!((2..last.total).contains(&rows), "{rows} of {}", last.total);
    assert!(case.folder("a").join("transcript.md").exists());
    assert!(!case.core.cancel_meeting_job("a".into()), "nothing runs");
    // The whole run again.
    case.model("sizes");
    let seen = case.run("a").await;
    assert!(
        seen.iter()
            .any(|j| j.kind == MeetingJobKind::Transcribe && j.total > last.done)
    );
    assert_eq!(case.state("a").0, MeetingState::Transcribed);
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_pieces_again() {
    let case = Case::new();
    case.put("voices", Some(&turns(&VOICES)));
    case.model("broken");
    case.meeting("a", &[], &sound(7));
    case.run("a").await;
    let before = case.transcript("a");
    let (state, error) = case.state("a");
    assert_eq!(state, MeetingState::Transcribed);
    assert!(before.failed > 2 && before.lines.is_empty());
    assert_eq!(
        error,
        Some(format!("{0} of {0} chunks failed", before.failed))
    );
    // The same model as in the run, also when the person has another one now.
    case.model("sizes");
    let count = case.core.retry_failed("a".into()).unwrap();
    assert_eq!(
        (count, case.wait("a").await[0].kind),
        (before.failed, MeetingJobKind::Retry)
    );
    assert_eq!(case.transcript("a").failed, before.failed);
    // That model is gone: now the one of the person.
    sql(
        &case.data(),
        "DELETE FROM model_configs WHERE model_id LIKE '%/broken'",
    );
    case.core.retry_failed("a".into()).unwrap();
    case.wait("a").await;
    let after = case.transcript("a");
    assert!(after.failed < before.failed && !after.lines.is_empty());
    assert!(
        after
            .lines
            .iter()
            .any(|l| l.speaker.as_deref() == Some("2")),
        "the voices stay"
    );
    let error = case.state("a").1;
    assert_eq!(
        error,
        (after.failed > 0).then(|| format!("{} chunks failed", after.failed))
    );
    if after.failed == 0 {
        assert_eq!(case.core.retry_failed("a".into()).unwrap(), 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_person_must_correct() {
    let case = Case::new();
    case.meeting("a", &sound(3), &[]);
    // One request says that the key is wrong. The other pieces do not ask again.
    case.model("refused");
    let asked = case.fake.seen().len();
    case.run("a").await;
    assert_eq!(case.state("a").0, MeetingState::Failed);
    assert!(case.fake.seen().len() <= asked + 1);
    // No key, no server, no model: before any work.
    case.core
        .set_setting(
            "meeting_stt_model".into(),
            Some(json!({ "provider": "deepgram", "model_id": "deepgram/nova-3" }).to_string()),
        )
        .unwrap();
    case.run("a").await;
    assert_eq!(
        case.state("a"),
        (
            MeetingState::Failed,
            Some("There is no API key for deepgram.".into())
        )
    );
    case.core
        .set_setting("meeting_stt_model".into(), None)
        .unwrap();
    case.core.remove_server(case.server.clone()).unwrap();
    case.run("a").await;
    assert_eq!(case.state("a").0, MeetingState::Failed);
    // What cannot start does not touch the old transcript.
    case.meeting("live", &sound(3), &[]);
    let other = case.dir.path().join("other");
    sql(&case.data(), &format!("UPDATE meetings SET status = 'recording' WHERE id = 'live';
        INSERT INTO meetings (id, status, audio_dir) VALUES ('gone', 'transcribed', NULL), ('foreign', 'transcribed', '{}')", other.display()));
    for id in ["live", "gone", "foreign", "nothing"] {
        assert!(
            matches!(
                case.core.transcribe_meeting(id.into()),
                Err(CoreError::Invalid { .. })
            ),
            "{id}"
        );
        assert!(
            case.core.retry_failed(id.into()).is_err()
                && case.core.identify_speakers(id.into()).await.is_err()
        );
        assert!(case.core.meeting_job(id.into()).is_none());
    }
    assert_eq!(case.state("gone").0, MeetingState::Transcribed);
    // The files are gone.
    fs::remove_file(case.folder("a").join("mic.wav")).unwrap();
    case.model("sizes");
    case.run("a").await;
    assert_eq!(case.state("a").0, MeetingState::Failed);
}

/// The model of the meeting is another local one than that of the dictation, so the dictation comes first.
#[tokio::test(flavor = "multi_thread")]
async fn a_dictation_comes_first() {
    let case = Case::new();
    fs::create_dir(case.dir.path().join("whisper")).unwrap();
    fs::write(case.dir.path().join("whisper/ggml-tiny.bin"), "x").unwrap();
    case.core
        .set_setting(
            "meeting_stt_model".into(),
            Some(
                json!({ "provider": "local-whisper", "model_id": "local-whisper/tiny" })
                    .to_string(),
            ),
        )
        .unwrap();
    case.meeting("a", &sound(3), &sound(5));
    case.model("sizes-1200");
    let core = case.core.clone();
    let dictation = tokio::spawn(async move {
        let options = DictationOptions {
            skip_cleanup: true,
            ..DictationOptions::default()
        };
        core.dictate(wav(&[900; 16_003]), options, Cancel::new(), None)
            .await
            .unwrap()
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    case.core.transcribe_meeting("a".into()).unwrap();
    let mut early = 0;
    while !dictation.is_finished() {
        early = early.max(case.core.meeting_job("a".into()).map_or(99, |j| j.done));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let ended = Instant::now();
    while case
        .core
        .meeting_job("a".into())
        .is_some_and(|j| j.done == 0)
    {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(early, 0, "nothing while the person dictates");
    assert!(
        ended.elapsed() >= Duration::from_millis(400),
        "and a while after it: {:?}",
        ended.elapsed()
    );
    case.wait("a").await;
    assert_eq!(case.state("a"), (MeetingState::Transcribed, None));
    // Also the search for the voices alone waits.
    case.put("voices", Some(&turns(&VOICES)));
    case.put("diarize.calls", None);
    let core = case.core.clone();
    let dictation = tokio::spawn(async move {
        let options = DictationOptions {
            skip_cleanup: true,
            ..DictationOptions::default()
        };
        core.dictate(wav(&[900; 16_003]), options, Cancel::new(), None)
            .await
            .unwrap()
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let core = case.core.clone();
    let voices = tokio::spawn(async move { core.identify_speakers("a".into()).await });
    dictation.await.unwrap();
    assert!(case.calls().is_empty(), "the diarizer waits");
    voices.await.unwrap().unwrap();
}

/// For a short piece the model writes the vocabulary back, so it does not get it.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_long_piece_gets_the_vocabulary() {
    let case = Case::new();
    case.core.add_vocabulary("Openstyle".into(), None).unwrap();
    case.core
        .set_setting("owner_name".into(), Some("Ana Lima".into()))
        .unwrap();
    case.meeting(
        "a",
        &talk(&[(1_000, 6_000), (9_000, 6_000), (900, 100)], 3),
        &[],
    );
    sql(
        &case.data(),
        "UPDATE meetings SET context = 'Tom Stone (Required)' WHERE id = 'a'",
    );
    case.run("a").await;
    let seen = case.fake.seen();
    let prompt = |r: &Value| r["body"]["prompt"].as_str().map(str::to_owned);
    let sizes: Vec<_> = seen
        .iter()
        .filter(|r| r["path"] == "speech")
        .map(|r| (r["body"]["file"]["bytes"].as_u64().unwrap(), prompt(r)))
        .collect();
    let short = |bytes: u64| bytes < 3 * 32_000;
    assert!(
        sizes.iter().any(|(b, _)| short(*b)) && sizes.iter().any(|(b, _)| !short(*b)),
        "{sizes:?}"
    );
    for (bytes, prompt) in sizes {
        assert_eq!(prompt.is_none(), short(bytes), "{bytes}");
        if let Some(prompt) = prompt {
            assert!(
                prompt.contains("Ana Lima, Tom Stone, Openstyle"),
                "{prompt}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn voices_and_their_names() {
    let case = Case::new();
    case.put("voices", Some(&turns(&VOICES)));
    case.meeting("a", &[], &sound(7));
    assert!(
        case.core.identify_speakers("a".into()).await.is_err(),
        "no transcript yet"
    );
    let seen = case.run("a").await;
    assert!(seen.iter().any(|j| j.finds_speakers), "{seen:?}");
    assert_eq!(
        case.calls(),
        [
            "--probe",
            &fs::canonicalize(case.folder("a").join("system.wav"))
                .unwrap()
                .to_string_lossy(),
            "--vad"
        ]
    );
    let labels = || -> Vec<String> {
        case.transcript("a")
            .speakers
            .iter()
            .map(|s| s.label.clone())
            .collect()
    };
    assert_eq!(labels(), ["1", "2"]);
    let name = |label: &str, name: Option<&str>| {
        case.core
            .name_speaker("a".into(), label.into(), name.map(Into::into))
    };
    let merge = |label: &str, into: Option<&str>| {
        case.core
            .merge_speaker("a".into(), label.into(), into.map(Into::into))
    };
    name("2", Some(" Ana Lima ")).unwrap();
    let line = |label: &str| {
        case.transcript("a")
            .lines
            .into_iter()
            .find(|l| l.speaker.as_deref() == Some(label))
            .unwrap()
    };
    assert_eq!(
        (line("2").name.as_deref(), line("1").name),
        (Some("Ana Lima"), None)
    );
    let page = || fs::read_to_string(case.folder("a").join("transcript.md")).unwrap();
    assert!(page().contains("Ana Lima:") && page().contains("Them 1:"));
    for bad in ["", "  ", &"x".repeat(81)] {
        assert!(name("2", Some(bad)).is_err());
    }
    assert!(
        name("9", Some("Tom")).is_err()
            && merge("1", Some("9")).is_err()
            && merge("1", Some("1")).is_err()
    );
    merge("1", Some("2")).unwrap();
    assert!(merge("2", Some("1")).is_err(), "no circle");
    assert!(
        case.transcript("a")
            .lines
            .iter()
            .all(|l| l.name.as_deref() == Some("Ana Lima"))
    );
    merge("1", None).unwrap();
    name("2", None).unwrap();
    assert!(!page().contains("Ana Lima"));
    // Again, only the voices. A fault keeps the old ones and their names.
    name("2", Some("Ana Lima")).unwrap();
    for (file, text) in [("voices", None), ("probe", Some("MISSING"))] {
        case.put("voices", Some(&turns(&VOICES)));
        case.put(file, text);
        assert!(case.core.identify_speakers("a".into()).await.is_err());
        assert_eq!(line("2").name.as_deref(), Some("Ana Lima"), "{file}");
    }
    case.put("probe", None);
    case.put("voices", Some(&turns(&[("X", 0.0, 60.0)])));
    case.core.identify_speakers("a".into()).await.unwrap();
    assert_eq!((labels(), line("1").name), (vec!["1".into()], None));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_language_of_a_meeting() {
    let case = Case::new();
    case.meeting("a", &sound(3), &[]);
    let sent = || -> Vec<Value> {
        case.fake
            .seen()
            .iter()
            .filter(|r| r["path"] == "speech")
            .map(|r| r["body"]["language"].clone())
            .collect()
    };
    let language = || case.transcript("a").language;
    case.run("a").await;
    assert_eq!(
        language(),
        None,
        "the person has no language in the settings"
    );
    assert!(sent().iter().all(Value::is_null));
    let of = |list: &str| {
        case.core
            .set_setting("languages".into(), Some(list.into()))
            .unwrap()
    };
    of("[\"pt\",\"en\"]");
    let before = sent().len();
    case.run("a").await;
    assert_eq!(language().as_deref(), Some("en"), "the text is English");
    let now = sent().split_off(before);
    assert!(
        now[0].is_null() && now[1..].iter().all(|l| l == "en"),
        "{now:?}"
    );
    // It stays, and only the person changes it.
    of("[\"pt\"]");
    case.run("a").await;
    assert_eq!(language().as_deref(), Some("en"));
    let set = |l: Option<&str>| {
        case.core
            .set_meeting_language("a".into(), l.map(Into::into))
    };
    assert!(set(Some("x")).is_err());
    set(None).unwrap();
    case.run("a").await;
    assert_eq!(language().as_deref(), Some("pt"));
}

/// The app ends in the middle. The next start says so, and the texts that are there stay.
#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_the_app_in_a_transcription() {
    let case = Case::new();
    case.model("sizes-300");
    case.meeting("a", &sound(3), &sound(5));
    case.core.transcribe_meeting("a".into()).unwrap();
    while case.core.meeting_job("a".into()).unwrap().done < 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (core, began) = (case.core.clone(), Instant::now());
    tokio::task::spawn_blocking(move || core.stop())
        .await
        .unwrap();
    assert!(began.elapsed() < Duration::from_secs(3));
    case.wait("a").await;
    assert_eq!(case.state("a").0, MeetingState::Transcribing);
    let vec0 = format!("{ROOT}/../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    let next = OpenstyleCore::new(
        case.data().to_string_lossy().into(),
        vec0,
        Programs::default(),
        Arc::new(NoSecrets),
    )
    .unwrap();
    let meeting = next.meeting("a".into()).unwrap();
    assert_eq!(meeting.state, MeetingState::Failed);
    assert!(meeting.error.unwrap().contains("app quit"));
    assert!(!next.transcript("a".into()).unwrap().lines.is_empty());
}

/// The real helper and its models hear two voices that this Mac makes.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "it needs the real helper and its models"]
async fn a_real_diarizer() {
    let case = Case::new();
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name}=<path>"));
    for (name, real) in [
        ("fluidaudio-diarize", var("OPENSTYLE_DIARIZE")),
        ("models", var("OPENSTYLE_VOICE_MODELS")),
    ] {
        let own = case.dir.path().join(name);
        let _ = fs::remove_file(&own).or_else(|_| fs::remove_dir_all(&own));
        std::os::unix::fs::symlink(real, own).unwrap();
    }
    let mut sound = vec![];
    let text = "Good morning. I looked at the plan for the garden, and I think that we can start with the trees next week.";
    for voice in ["Samantha", "Daniel", "Samantha", "Daniel"] {
        let file = case.dir.path().join("say.wav");
        let done = Command::new("/usr/bin/say")
            .args(["-v", voice, "--data-format=LEI16@16000", "-o"])
            .arg(&file)
            .arg(text)
            .status();
        assert!(done.unwrap().success());
        let bytes = openstyle_meetings::tracks::read(&file).unwrap().pcm;
        sound.extend(bytes);
        sound.extend([0; 16_000]);
    }
    case.meeting("a", &[], &sound);
    case.run("a").await;
    let transcript = case.transcript("a");
    println!(
        "real: {} texts, {} voices",
        transcript.lines.len(),
        transcript.speakers.len()
    );
    assert_eq!(transcript.speakers.len(), 2);
}

/// The end of the app and a cancel both end the helper at once, in each phase that uses it.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_does_not_answer() {
    for (phase, file) in [
        ("voices", "voices"),
        ("speech", "vad"),
        ("again", "voices"),
        ("probe", "probe"),
    ] {
        for stop in [false, true] {
            let case = Case::new();
            case.put("voices", Some(&turns(&VOICES)));
            case.meeting("a", &[], &sound(7));
            let again = ["again", "probe"].contains(&phase);
            if again {
                case.run("a").await;
                case.core
                    .name_speaker("a".into(), "2".into(), Some("Ana".into()))
                    .unwrap();
            }
            case.put(file, Some("wait"));
            let work = if again {
                let core = case.core.clone();
                Some(tokio::spawn(async move {
                    core.identify_speakers("a".into()).await
                }))
            } else {
                case.core.transcribe_meeting("a".into()).unwrap();
                None
            };
            case.until(phase, || case.alive() == 1).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            let began = Instant::now();
            if stop {
                let core = case.core.clone();
                tokio::task::spawn_blocking(move || core.stop())
                    .await
                    .unwrap();
                assert_eq!(case.alive(), 0, "{phase}");
                assert!(case.core.meeting_job("a".into()).is_none(), "{phase}");
                let late = case.core.transcribe_meeting("a".into());
                assert!(matches!(late, Err(CoreError::Cancelled)), "{phase}");
            } else {
                assert!(case.core.cancel_meeting_job("a".into()));
                case.until(phase, || {
                    case.core.meeting_job("a".into()).is_none() && case.alive() == 0
                })
                .await;
            }
            assert!(
                began.elapsed() < Duration::from_secs(2),
                "{phase}: {:?}",
                began.elapsed()
            );
            if let Some(work) = work {
                assert!(
                    matches!(work.await.unwrap(), Err(CoreError::Cancelled)),
                    "{phase}"
                );
                let names: Vec<_> = case
                    .transcript("a")
                    .speakers
                    .into_iter()
                    .filter_map(|s| s.name)
                    .collect();
                assert_eq!(names, ["Ana"], "{phase}: the old names stay");
            } else if !stop {
                assert_eq!(case.state("a").1.as_deref(), Some("Cancelled by user"));
            }
        }
    }
}

/// A fault stops the work, and the file with the last good transcript stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_fault_keeps_the_file() {
    let case = Case::new();
    case.meeting("a", &sound(3), &[]);
    case.run("a").await;
    let good = case.page("a");
    assert!(good.contains("garden"));
    let count = || {
        case.fake
            .seen()
            .iter()
            .filter(|r| r["path"] == "speech")
            .count()
    };
    for (model, text) in [
        ("refused", "HTTP 401"),
        ("missing", "does not have this model"),
    ] {
        case.model(model);
        let before = count();
        case.run("a").await;
        let (state, error) = case.state("a");
        assert_eq!(state, MeetingState::Failed);
        assert!(error.as_ref().unwrap().contains(text), "{error:?}");
        assert_eq!(count(), before + 1, "{model}: no second try");
        assert_eq!(case.page("a"), good, "{model}");
    }
    // The same when only the failed pieces are tried again.
    case.model("broken");
    case.run("a").await;
    let page = case.page("a");
    sql(
        &case.data(),
        "DELETE FROM model_configs WHERE model_id LIKE '%/broken'",
    );
    case.model("missing");
    fs::write(case.folder("a").join("transcript.md"), "mine").unwrap();
    case.core.retry_failed("a".into()).unwrap();
    case.wait("a").await;
    assert!(page != "mine" && case.page("a") == "mine");
}

/// The voices cannot be saved: the texts are still good.
#[tokio::test(flavor = "multi_thread")]
async fn voices_that_cannot_be_saved() {
    let case = Case::new();
    case.put("voices", Some(&turns(&VOICES)));
    case.meeting("a", &[], &sound(7));
    case.run("a").await;
    case.core
        .name_speaker("a".into(), "1".into(), Some("Ana".into()))
        .unwrap();
    sql(
        &case.data(),
        "CREATE TRIGGER no BEFORE INSERT ON meeting_diarizer_turns BEGIN SELECT RAISE(ABORT, 'no'); END",
    );
    case.run("a").await;
    let after = case.transcript("a");
    assert_eq!(case.state("a"), (MeetingState::Transcribed, None));
    assert!(!after.lines.is_empty() && after.lines.iter().all(|l| l.speaker.is_none()));
    assert_eq!(after.lost_names, ["Ana"]);

    // The same when only the voices are looked for. The old ones stay, and so do their names.
    let case = Case::new();
    case.put("voices", Some(&turns(&VOICES)));
    case.meeting("a", &[], &sound(7));
    case.run("a").await;
    case.core
        .name_speaker("a".into(), "1".into(), Some("Ana".into()))
        .unwrap();
    let (before, page) = (case.transcript("a"), case.page("a"));
    case.put("voices", Some(&turns(&[("X", 0.0, 60.0)])));
    for (name, event) in [
        ("turns", "BEFORE INSERT ON meeting_diarizer_turns"),
        ("names", "BEFORE DELETE ON meeting_speakers"),
    ] {
        sql(
            &case.data(),
            &format!("CREATE TRIGGER {name} {event} BEGIN SELECT RAISE(ABORT, 'no'); END"),
        );
        assert!(
            !case.core.identify_speakers("a".into()).await.unwrap(),
            "{name}"
        );
        assert_eq!(
            (case.transcript("a"), case.page("a")),
            (before.clone(), page.clone()),
            "{name}"
        );
        sql(&case.data(), &format!("DROP TRIGGER {name}"));
    }
    assert!(case.core.identify_speakers("a".into()).await.unwrap());
    assert!(
        case.transcript("a")
            .speakers
            .iter()
            .all(|s| s.name.is_none())
    );
}

/// This model cannot find a language. So nothing is asked and nothing is stored.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_cannot_find_the_language() {
    let case = Case::new();
    for file in [
        "profile.txt",
        "data/model/CohereEncoder.mlmodelc",
        "compare/twin/search/inputs/Frontier.mlmodelc",
        ".ready.json",
    ] {
        let file = case
            .dir
            .path()
            .join("coreml/cohere-2-nano-coreml")
            .join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "{}").unwrap();
    }
    let model =
        json!({ "provider": "local-coreml", "model_id": "local-coreml/cohere-2-nano-coreml" });
    case.core
        .set_setting("meeting_stt_model".into(), Some(model.to_string()))
        .unwrap();
    case.core
        .set_setting("languages".into(), Some("[\"pt\",\"en\"]".into()))
        .unwrap();
    case.meeting("a", &sound(3), &[]);
    case.run("a").await;
    let first = case.transcript("a");
    assert_eq!(
        (case.state("a").0, &first.language),
        (MeetingState::Transcribed, &None)
    );
    // The false worker writes the request that it got as its text, with its number.
    let asked = |t: &Transcript, part: &str| t.lines.iter().all(|l| l.text.contains(part));
    assert!(
        !first.lines.is_empty() && asked(&first, r#""language":"pt""#),
        "{:?}",
        first.lines
    );
    // The person knows it better.
    case.core
        .set_meeting_language("a".into(), Some("en".into()))
        .unwrap();
    case.run("a").await;
    let second = case.transcript("a");
    assert!(asked(&second, r#""language":"en""#));
}

/// The row of one meeting names the folder of another one.
#[tokio::test(flavor = "multi_thread")]
async fn only_its_own_folder() {
    let case = Case::new();
    case.meeting("a", &sound(3), &[]);
    case.meeting("b", &sound(5), &[]);
    let folder = case.folder("b");
    sql(
        &case.data(),
        &format!(
            "UPDATE meetings SET audio_dir = '{}' WHERE id = 'a'",
            folder.display()
        ),
    );
    assert!(matches!(
        case.core.transcribe_meeting("a".into()),
        Err(CoreError::Invalid { .. })
    ));
    assert!(!folder.join("transcript.md").exists());
    // A file that is a link.
    fs::rename(folder.join("mic.wav"), case.dir.path().join("outside.wav")).unwrap();
    std::os::unix::fs::symlink(case.dir.path().join("outside.wav"), folder.join("mic.wav"))
        .unwrap();
    assert!(case.core.transcribe_meeting("b".into()).is_err());
}

/// Starts at the same time as the end of the app: each one is refused or ended, and none goes on.
#[tokio::test(flavor = "multi_thread")]
async fn starts_at_the_end() {
    for round in 0..8u64 {
        let case = Case::new();
        case.model("sizes-3000");
        for n in 0..40 {
            case.meeting(&format!("m{n}"), &sound(3), &[]);
        }
        let core = case.core.clone();
        let starts = std::thread::spawn(move || {
            (0..40)
                .filter(|n| core.transcribe_meeting(format!("m{n}")).is_ok())
                .count()
        });
        tokio::time::sleep(Duration::from_millis(round)).await;
        let (began, core) = (Instant::now(), case.core.clone());
        tokio::task::spawn_blocking(move || core.stop())
            .await
            .unwrap();
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "{:?}",
            began.elapsed()
        );
        let count = starts.join().unwrap();
        for n in 0..40 {
            assert!(
                case.core.meeting_job(format!("m{n}")).is_none(),
                "{count} started"
            );
        }
    }
}

const ALIGNER: &str = "mlx-community/Qwen3-ForcedAligner-0.6B-8bit";
const COHERE: &str = "cohere-transcribe-2.0-8bit";

/// Many changes of the voice, also in the middle of a piece.
fn many_turns(seed: u32) -> String {
    let mut at = 0.0;
    let all: Vec<_> = (0..24u32)
        .map(|n| {
            let start = at;
            at += 2.0 + f64::from((n * 37 + seed * 53) % 60) / 10.0;
            (
                ["S1", "S2", "S3"][((n * n + seed) % 3) as usize],
                start,
                at - 0.1,
            )
        })
        .collect();
    turns(&all)
}

/// A text with several voices becomes a text for each, with the time of its words.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_parts_as_the_electron_app() {
    let case = Case::with(true);
    case.install(ALIGNER);
    case.install("mlx-community/cohere-transcribe-2.0-8bit");
    case.core
        .set_setting("languages".into(), Some("[\"pt\"]".into()))
        .unwrap();
    let ids: Vec<String> = (0..24).map(|n| format!("m{n}")).collect();
    for (n, id) in ids.iter().enumerate() {
        let n = n as u32;
        let parts: Vec<_> = (0..12)
            .map(|i| {
                (
                    4_000 + (i * 1_733 + n * 577) % 9_000,
                    100 + (i * 211 + n * 91) % 900,
                )
            })
            .collect();
        let parts = if n < 10 {
            parts
        } else {
            vec![(9_000 + n * 41, 0)]
        };
        case.meeting(id, &[], &talk(&parts, 11 + u64::from(n)));
    }
    let theirs = case.theirs();
    let mut requests = vec![];
    for (n, id) in ids.iter().enumerate() {
        // By turns: the aligner, and the words of the model itself.
        let (provider, model) = match n % 2 {
            0 => ("server", case.model_id("sizes")),
            _ => ("local-mlx", format!("local-mlx/{COHERE}")),
        };
        let own = json!({ "provider": provider, "model_id": model });
        case.core
            .set_setting("meeting_stt_model".into(), Some(own.to_string()))
            .unwrap();
        let voices = match n {
            // The second voice starts 100 ms before the end of the piece. Its first words are near to it, but
            // the piece still has one voice.
            10.. => turns(&[
                ("S1", 0.0, n as f64 / 4.0),
                ("S2", 8.9 + n as f64 * 0.041, 60.0),
            ]),
            _ => many_turns(n as u32),
        };
        case.put("voices", Some(&voices));
        requests.push(json!(["", "fakes", { "voices": voices, "vad": null, "provider": provider, "model": model, "language": "pt", "aligner": true }]));
        requests.push(json!(["POST", format!("/{id}/transcribe"), null]));
        requests.push(json!(["GET", format!("wait/{id}"), null]));
        case.run(id).await;
    }
    routes(&theirs, &requests);
    let own = state(&case.data());
    same(&own, &state(&theirs));
    let rows = own["segments"].as_array().unwrap();
    let split = |odd: usize| {
        let of = rows.iter().filter(|r| {
            let id = r["id"].as_str().unwrap();
            let n: usize = r["meeting_id"].as_str().unwrap()[1..].parse().unwrap();
            n % 2 == odd && id.matches(':').count() == 3
        });
        of.count()
    };
    println!(
        "{} rows, {} parts of the aligner, {} of the model",
        rows.len(),
        split(0),
        split(1)
    );
    assert!(split(0) > 5 && split(1) > 5);
}

/// The first meeting with voices gets the aligner in the background, and the next one uses it.
#[tokio::test(flavor = "multi_thread")]
async fn the_aligner_comes_by_itself() {
    let case = Case::with(true);
    case.core
        .set_setting("languages".into(), Some("[\"pt\"]".into()))
        .unwrap();
    for id in ["none", "a", "b", "c"] {
        case.meeting(id, &[], &talk(&[(9_000, 300); 5], 5));
    }
    let there = || case.hub(ALIGNER).exists();
    // Without voices nobody needs it.
    case.run("none").await;
    assert!(!there());
    case.put("voices", Some(&many_turns(1)));
    case.fake.hub("gone");
    case.run("a").await;
    let parts = |id: &str| {
        case.transcript(id)
            .lines
            .iter()
            .filter(|l| l.id.matches(':').count() == 3)
            .count()
    };
    assert_eq!(parts("a"), 0, "this one is cut");
    // That download failed. The next meeting tries it again.
    case.fake.hub("normal");
    let began = Instant::now();
    case.run("b").await;
    while parts("b") == 0 {
        assert!(began.elapsed() < Duration::from_secs(20));
        case.run("b").await;
    }
    assert!(parts("b") > 1, "{:?}", case.transcript("b").lines);
    // It is no speech model, so the person never sees it.
    let all = case.core.models().unwrap();
    assert!(all.iter().all(|m| !m.choice.id.contains("aligner")));
    // It does not know this language.
    case.core
        .set_meeting_language("c".into(), Some("pl".into()))
        .unwrap();
    case.run("c").await;
    assert_eq!(parts("c"), 0);
}

/// The aligner takes the place of the speech model of a dictation, so it waits. A cancel in this time
/// keeps the transcript, with one voice for each text.
#[tokio::test(flavor = "multi_thread")]
async fn a_dictation_comes_before_the_aligner() {
    let case = Case::with(true);
    case.install(ALIGNER);
    case.core
        .set_setting("languages".into(), Some("[\"pt\"]".into()))
        .unwrap();
    case.put("voices", Some(&many_turns(1)));
    case.meeting("a", &[], &talk(&[(9_000, 300); 3], 5));
    let parts = || {
        case.transcript("a")
            .lines
            .iter()
            .filter(|l| l.id.matches(':').count() == 3)
            .count()
    };
    case.run("a").await;
    assert!(parts() > 1);
    let model = case.model_id("sizes-1500");
    let voice = ModelChoice {
        provider: "server".into(),
        id: model,
        name: "slow".into(),
    };
    let meeting = json!({ "provider": "server", "model_id": case.model_id("sizes") });
    case.core
        .set_setting("meeting_stt_model".into(), Some(meeting.to_string()))
        .unwrap();
    case.core
        .set_default_model(ModelKind::Voice, voice)
        .unwrap();
    for cancel in [false, true] {
        let core = case.core.clone();
        let dictation = tokio::spawn(async move {
            let options = DictationOptions {
                skip_cleanup: true,
                ..DictationOptions::default()
            };
            core.dictate(wav(&[900; 16_003]), options, Cancel::new(), None)
                .await
                .unwrap()
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        case.core.transcribe_meeting("a".into()).unwrap();
        // All pieces are heard, because the server is not on this Mac. Only the aligner waits.
        while case
            .core
            .meeting_job("a".into())
            .is_some_and(|j| j.total == 0 || j.done < j.total)
        {
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
        assert!(!dictation.is_finished());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(case.core.meeting_job("a".into()).is_some() && parts() == 0);
        if cancel {
            assert!(case.core.cancel_meeting_job("a".into()));
            case.wait("a").await;
            assert!(!dictation.is_finished());
        }
        dictation.await.unwrap();
        case.wait("a").await;
        assert_eq!(case.state("a").0, MeetingState::Transcribed);
        assert_eq!(parts() == 0, cancel);
        assert!(
            case.transcript("a")
                .lines
                .iter()
                .all(|l| l.speaker.is_some())
        );
    }
}

/// A cancel ends also the call of the aligner that is on its way, and the transcript is complete.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_ends_the_aligner() {
    let case = Case::with(true);
    case.install(ALIGNER);
    case.core
        .set_setting("languages".into(), Some("[\"pt\"]".into()))
        .unwrap();
    case.put("voices", Some(&many_turns(1)));
    case.put("align.wait", Some(""));
    case.meeting("a", &[], &talk(&[(9_000, 300); 3], 5));
    case.core.transcribe_meeting("a".into()).unwrap();
    let job = || case.core.meeting_job("a".into());
    case.until("the texts", || {
        job().is_some_and(|j| j.total > 0 && j.done == j.total)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let models = || common::models(&case.dir.path().join("mlx"));
    assert_eq!(models(), 1);
    let began = Instant::now();
    assert!(case.core.cancel_meeting_job("a".into()));
    case.wait("a").await;
    assert_eq!(models(), 0, "nothing works on for nobody");
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(case.state("a").0, MeetingState::Transcribed);
    assert!(
        case.transcript("a")
            .lines
            .iter()
            .all(|l| l.speaker.is_some())
    );
}

/// The download of the aligner ends with the meetings that wanted it, and only then.
#[tokio::test(flavor = "multi_thread")]
async fn the_aligner_goes_with_its_meetings() {
    let names: [&[(&str, bool)]; 4] = [
        &[("a", true)],
        &[("a", true), ("b", true)],
        // One meeting came to its end, so the next one can use it.
        &[("a", false), ("b", true)],
        &[("a", true), ("b", false)],
    ];
    for (n, all) in names.into_iter().enumerate() {
        let case = Case::with(true);
        case.put("voices", Some(&many_turns(1)));
        case.fake.hub("slow"); // it stops half way
        let part = || {
            let find = Command::new("/usr/bin/find")
                .arg(case.dir.path().join("hf"))
                .args(["-name", "*openstyle-part*"])
                .output();
            !find.unwrap().stdout.is_empty()
        };
        for (id, cancelled) in all {
            case.model(if *cancelled { "sizes-700" } else { "sizes" });
            case.meeting(id, &[], &talk(&[(9_000, 300); 9], 5));
            case.core.transcribe_meeting((*id).into()).unwrap();
            let hears = || {
                case.core
                    .meeting_job((*id).into())
                    .is_none_or(|j| j.total > 0)
            };
            case.until("the pieces", hears).await;
        }
        case.until("the download", &part).await;
        let mut left = all.len();
        for (id, cancelled) in all {
            if *cancelled {
                assert!(case.core.cancel_meeting_job((*id).into()));
            }
            case.wait(id).await;
            left -= 1;
            if left > 0 {
                assert!(part(), "{n}: another meeting wants it");
            }
        }
        if all.iter().all(|(_, cancelled)| *cancelled) {
            case.until("its end", || !part()).await;
        } else {
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(part(), "{n}: it goes on");
        }
    }
}

/// Another meeting needs the aligner in the moment of a cancel. It gets its words.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_of_one_meeting_leaves_the_other_one() {
    for round in 0..6u64 {
        let case = Case::with(true);
        case.install(ALIGNER);
        case.core
            .set_setting("languages".into(), Some("[\"pt\"]".into()))
            .unwrap();
        case.put("voices", Some(&many_turns(1)));
        for id in ["a", "b"] {
            case.meeting(id, &[], &talk(&[(9_000, 300); 9], 5));
            case.core.transcribe_meeting(id.into()).unwrap();
        }
        case.until("the aligner", || {
            common::models(&case.dir.path().join("mlx")) == 1
        })
        .await;
        tokio::time::sleep(Duration::from_millis(round * 7)).await;
        case.core.cancel_meeting_job("a".into());
        case.wait("b").await;
        case.wait("a").await;
        let parts = case
            .transcript("b")
            .lines
            .iter()
            .filter(|l| l.id.matches(':').count() == 3)
            .count();
        assert!(parts > 5, "{round}: {parts}");
    }
}

/// A meeting wants the aligner while the cancel of the last other one ends its download.
#[tokio::test(flavor = "multi_thread")]
async fn a_wish_in_the_moment_of_a_cancel() {
    for round in 0..10u64 {
        let case = Case::with(true);
        case.put("voices", Some(&many_turns(1)));
        case.fake.hub("slow"); // it stops half way
        case.model("sizes-700");
        for id in ["a", "c"] {
            case.meeting(id, &[], &talk(&[(9_000, 300); 9], 5));
        }
        let parts = || {
            let find = Command::new("/usr/bin/find")
                .arg(case.dir.path().join("hf"))
                .args(["-name", "*openstyle-part*"])
                .output();
            String::from_utf8(find.unwrap().stdout)
                .unwrap()
                .lines()
                .count()
        };
        case.core.transcribe_meeting("a".into()).unwrap();
        case.until("the download", || parts() > 0).await;
        // The wish comes some moments after the start: before, in and after the cancel.
        case.core.transcribe_meeting("c".into()).unwrap();
        tokio::time::sleep(Duration::from_millis(round * 15)).await;
        assert!(case.core.cancel_meeting_job("a".into()));
        case.wait("a").await;
        let hears = || {
            case.core
                .meeting_job("c".into())
                .is_some_and(|j| j.total > 0)
        };
        case.until("the pieces", hears).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(parts() > 0, "{round}: c still wants it");
        assert!(case.core.cancel_meeting_job("c".into()));
        case.wait("c").await;
        case.until("its end", || parts() == 0).await;
    }
}

/// When the person wants it, Enhance starts after a good transcription, and only then.
#[tokio::test]
async fn enhance_starts_by_itself() {
    let case = Case::new();
    let parts: Vec<(u32, u32)> = (0..14)
        .map(|n| {
            (
                400 + (n * 1_733 + 577) % 9_000,
                300 + (n * 2_111 + 991) % 6_500,
            )
        })
        .collect();
    let sound = talk(&parts, 11);
    for (id, on, llm, wanted) in [
        ("a", "false", true, false),
        ("b", "true", false, false),
        ("c", "true", true, true),
    ] {
        case.core
            .set_setting("meeting_enhance_auto_run".into(), Some(on.into()))
            .unwrap();
        if llm {
            let model = ModelChoice {
                provider: "server".into(),
                id: case.model_id("notes"),
                name: "notes".into(),
            };
            case.core.set_default_model(ModelKind::Llm, model).unwrap();
        } else {
            sql(&case.data(), "DELETE FROM model_configs WHERE type = 'llm'");
        }
        case.meeting(id, &sound, &[]);
        case.run(id).await;
        assert!([MeetingState::Transcribed, MeetingState::Summarized].contains(&case.state(id).0));
        assert!(!case.transcript(id).lines.is_empty());
        if wanted {
            let run = || case.core.meeting_notes(id.into()).unwrap().run;
            case.until("it starts", || run().is_some()).await;
            case.wait(id).await;
            assert!(matches!(
                run().unwrap().state,
                MeetingRunState::Succeeded | MeetingRunState::Partial
            ));
            assert_eq!(
                sql(&case.data(), "SELECT started_by FROM llm_runs").trim(),
                r#"[{"started_by":"auto"}]"#
            );
        } else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(
                case.core.meeting_notes(id.into()).unwrap().run.is_none(),
                "{id}"
            );
        }
    }
    // Not after a cancel.
    case.model("sizes-400");
    case.meeting("d", &talk(&[(4_000, 900); 12], 5), &[]);
    case.core.transcribe_meeting("d".into()).unwrap();
    case.until("a piece", || {
        case.core
            .meeting_job("d".into())
            .is_some_and(|j| j.total > 0)
    })
    .await;
    case.core.cancel_meeting_job("d".into());
    case.wait("d").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(case.core.meeting_notes("d".into()).unwrap().run.is_none());
}

/// Enhance after a transcription is not work of the batch: the next meeting does not wait for it, and a cancel
/// of the batch leaves it.
#[tokio::test(flavor = "multi_thread")]
async fn a_batch_does_not_wait_for_enhance() {
    let case = Case::new();
    let core = &case.core;
    core.set_setting("meeting_enhance_auto_run".into(), Some("true".into()))
        .unwrap();
    let model = ModelChoice {
        provider: "server".into(),
        id: case.model_id("silent"),
        name: "silent".into(),
    };
    core.set_default_model(ModelKind::Llm, model).unwrap();
    for id in ["a", "b"] {
        case.meeting(id, &talk(&[(4_000, 900); 3], 5), &[]);
    }
    let of = BatchOf::Meetings {
        ids: vec!["a".into(), "b".into()],
    };
    core.start_meeting_batch(MeetingWork::Transcribe, of)
        .unwrap();
    case.until("the end", || !core.meeting_batch().active).await;
    let end = core.meeting_batch();
    assert_eq!((end.done, end.cancelled), (2, 0), "{end:?}");
    let enhances = |id: &str| {
        core.meeting_job(id.into())
            .is_some_and(|j| j.kind == MeetingJobKind::Enhance && !j.cancelled)
    };
    case.until("both", || enhances("a") && enhances("b")).await;
    core.cancel_meeting_batch();
    assert!(enhances("a") && enhances("b"));
    for id in ["a", "b"] {
        assert!(core.cancel_meeting_job(id.into()));
        case.wait(id).await;
    }
}

/// From the transcription to Enhance, the meeting always has its place. So a cancel never goes nowhere.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_between_transcription_and_enhance() {
    let case = Case::new();
    case.core
        .set_setting("meeting_enhance_auto_run".into(), Some("true".into()))
        .unwrap();
    let model = ModelChoice {
        provider: "server".into(),
        id: case.model_id("notes-100"),
        name: "notes-100".into(),
    };
    case.core.set_default_model(ModelKind::Llm, model).unwrap();
    let parts: Vec<(u32, u32)> = (0..14)
        .map(|n| {
            (
                400 + (n * 1_733 + 577) % 9_000,
                300 + (n * 2_111 + 991) % 6_500,
            )
        })
        .collect();
    let sound = talk(&parts, 11);
    for (id, cancel) in [("a", false), ("b", true), ("c", true), ("d", true)] {
        case.meeting(id, &sound, &[]);
        case.core.transcribe_meeting(id.into()).unwrap();
        let core = case.core.clone();
        // Without a pause, so that it also sees a short gap.
        let watch = move || {
            let began = Instant::now();
            loop {
                assert!(began.elapsed() < Duration::from_secs(20));
                let job = core.meeting_job(id.into()).expect("there is always a job");
                if job.kind == MeetingJobKind::Enhance {
                    return cancel && core.cancel_meeting_job(id.into());
                }
            }
        };
        let cancelled = tokio::task::spawn_blocking(watch).await.unwrap();
        assert_eq!(cancelled, cancel);
        case.wait(id).await;
        let run = case.core.meeting_notes(id.into()).unwrap().run.unwrap();
        assert_eq!(
            run.state == MeetingRunState::Cancelled,
            cancel,
            "{id} {run:?}"
        );
    }
}

/// After a new transcript, the numbers of the voices are other ones. And the look through older meetings waits for the
/// person who dictates, and ends when the person wants it.
#[tokio::test(flavor = "multi_thread")]
async fn old_marks_go_and_the_look_ends() {
    let case = Case::new();
    case.model("sizes");
    case.meeting("a", &[], &talk(&[(900, 900); 9], 7));
    case.put(
        "voices",
        Some(&turns(&[("S1", 0.0, 7.0), ("S2", 7.2, 60.0)])),
    );
    case.run("a").await;
    let count = |table: &str| -> usize {
        let rows = sql(&case.data(), &format!("SELECT 1 FROM {table}"));
        serde_json::from_str::<Vec<Value>>(&rows)
            .unwrap_or_default()
            .len()
    };
    assert_eq!(count("meeting_speaker_embeddings"), 2);
    let place = |label: &str| VoicePlace {
        meeting: "a".into(),
        title: None,
        started_at: None,
        folder: None,
        label: label.into(),
        speech_ms: 0,
        has_sound: true,
    };
    sql(
        &case.data(),
        "UPDATE meeting_speaker_embeddings SET speech_ms = 40000;",
    );
    assert_eq!(
        case.core
            .confirm_voice("a".into(), "1".into(), "Ana".into())
            .unwrap(),
        VoiceLearned::Learned
    );
    case.core.refuse_voice("a".into(), "1".into()).unwrap();
    case.core.voices_are_noise(vec![place("2")]).unwrap();
    assert_eq!(
        (
            count("speaker_voiceprint_rejections"),
            count("meeting_speaker_noise")
        ),
        (1, 1)
    );
    case.run("a").await;
    assert_eq!(
        (
            count("speaker_voiceprint_rejections"),
            count("meeting_speaker_noise")
        ),
        (0, 0)
    );
    assert_eq!(
        count("meeting_speaker_embeddings"),
        2,
        "also the one that was a noise"
    );

    sql(&case.data(), "DELETE FROM meeting_speaker_embeddings;");
    case.model("sizes-2000");
    let core = case.core.clone();
    let dictation = tokio::spawn(async move {
        let options = DictationOptions {
            skip_cleanup: true,
            ..DictationOptions::default()
        };
        core.dictate(wav(&[900; 16_003]), options, Cancel::new(), None)
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    case.put("diarize.calls", None);
    case.core.scan_voices().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let scan = case.core.voice_scan();
    assert!(
        scan.runs && scan.done == 0 && scan.title.is_some(),
        "{scan:?}"
    );
    assert!(
        case.calls().is_empty(),
        "the diarizer waits for the dictation"
    );
    case.core.cancel_voice_scan();
    let began = Instant::now();
    while case.core.voice_scan().runs {
        assert!(began.elapsed() < Duration::from_secs(1), "it does not end");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        !dictation.is_finished(),
        "the cancel came before the end of the dictation"
    );
    assert_eq!(case.core.voice_scan().ended, Some(ScanEnd::Cancelled));
    assert!(case.core.meeting_job("a".into()).is_none());
    assert_eq!(count("meeting_speaker_embeddings"), 0);
    let _ = dictation.await;
}

/// What the person says about a voice while a new transcript comes is newer than the old name.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_in_the_meantime() {
    let case = Case::new();
    case.put("voices", Some(&turns(&VOICES)));
    case.meeting("a", &[], &sound(7));
    case.run("a").await;
    let names = || -> Vec<(String, Option<String>)> {
        let all = case.transcript("a").speakers.into_iter();
        all.map(|s| (s.label, s.name)).collect()
    };
    let confirm = |label: &str, name: &str| {
        let done = case
            .core
            .confirm_voice("a".into(), label.into(), name.into());
        done.unwrap()
    };
    confirm("1", "Old");
    confirm("2", "Zoe");
    case.model("sizes-400");
    case.core.transcribe_meeting("a".into()).unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(case.core.meeting_job("a".into()).is_some());
    confirm("1", "New");
    case.wait("a").await;
    let named = |label: &str, name: &str| (label.to_owned(), Some(name.to_owned()));
    assert_eq!(names(), [named("1", "New"), named("2", "Zoe")]);
    assert!(case.transcript("a").lost_names.is_empty());

    // Also when there was no name before.
    sql(&case.data(), "DELETE FROM meeting_speakers;");
    case.core.transcribe_meeting("a".into()).unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    confirm("2", "New");
    case.wait("a").await;
    assert_eq!(names(), [("1".into(), None), named("2", "New")]);
}

/// The diarizer hears nobody the next time: no voice of before stays.
#[tokio::test(flavor = "multi_thread")]
async fn voices_that_are_not_there_any_more() {
    let case = Case::new();
    let count = |table: &str| -> usize {
        let rows = sql(&case.data(), &format!("SELECT 1 FROM {table}"));
        let rows = serde_json::from_str::<Vec<Value>>(&rows);
        rows.unwrap_or_default().len()
    };
    let all = || {
        [
            "meeting_speaker_embeddings",
            "meeting_speaker_noise",
            "speaker_voiceprint_rejections",
        ]
        .map(count)
    };
    for (id, again) in [("a", true), ("b", false), ("c", true)] {
        case.put("voices", Some(&turns(&VOICES)));
        case.meeting(id, &[], &sound(7));
        case.run(id).await;
        sql(
            &case.data(),
            &format!(
                "INSERT OR IGNORE INTO speaker_voiceprints (id, display_name, name_norm, embedding, updated_at, created_at) VALUES ('p', 'P', 'p', X'0000803f', 1, 1);
                 INSERT INTO meeting_speaker_noise VALUES ('{id}', '2', 1); INSERT INTO speaker_voiceprint_rejections VALUES ('{id}', '1', 'p', 1);
                 UPDATE meeting_speakers SET suggested_name = 'P' WHERE meeting_id = '{id}';"
            ),
        );
        assert_eq!(all(), [2, 1, 1], "{id}");
        // No voice at all, a voice without its numbers, or a diarizer that does not work.
        let mut mute: Value = serde_json::from_str(&turns(&VOICES)).unwrap();
        mute["embeddings"] = json!({});
        let now = match id {
            "a" => Some(turns(&[])),
            "b" => Some(mute.to_string()),
            _ => None,
        };
        case.put("voices", now.as_deref());
        match again {
            true => _ = case.run(id).await,
            false => assert!(case.core.identify_speakers(id.into()).await.unwrap()),
        }
        assert_eq!(all(), [0, 0, 0], "{id}");
    }
}

/// A cancel in the last part of the look takes all of that part back.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_at_the_end_of_the_look() {
    let case = Case::new();
    case.put("voices", Some(&turns(&VOICES)));
    for id in ["a", "b"] {
        case.meeting(id, &[], &sound(7));
        case.run(id).await;
    }
    let data = case.data();
    // `a` has a name to learn, and the same voice has no name in `b`.
    sql(
        &data,
        "UPDATE meeting_speaker_embeddings SET speech_ms = 40000; INSERT OR REPLACE INTO meeting_speakers (meeting_id, speaker_label, display_name, confirmed_at, updated_at) VALUES ('a', '1', 'Ana', 1, 1);",
    );
    let rows = || {
        [
            "speaker_voiceprints",
            "meeting_speakers",
            "meeting_speaker_embeddings",
        ]
        .map(|t| sqlite("-quote", &data, &format!("SELECT * FROM {t} ORDER BY 1, 2")))
    };
    let before = rows();
    // Another program writes, so the first change of the look waits.
    let mut other = Command::new("/usr/bin/sqlite3");
    let other = other.arg(data.join("openstyle-native.sqlite"));
    let mut other = other
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut say = other.stdin.take().unwrap();
    std::io::Write::write_all(&mut say, b"BEGIN IMMEDIATE; SELECT 'on';\n").unwrap();
    std::io::Read::read_exact(other.stdout.as_mut().unwrap(), &mut [0; 3]).unwrap();
    case.core.scan_voices().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let now = case.core.voice_scan();
    case.core.cancel_voice_scan();
    std::io::Write::write_all(&mut say, b"COMMIT;\n").unwrap();
    drop(say);
    other.wait().unwrap();
    assert!(now.runs && now.title.is_none(), "{now:?}");
    let end = async || {
        while case.core.voice_scan().runs {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        case.core.voice_scan()
    };
    let cancelled = end().await;
    assert_eq!(cancelled.ended, Some(ScanEnd::Cancelled), "{cancelled:?}");
    assert_eq!(rows(), before);
    // Without a cancel it learns, and it finds the voice in the other meeting.
    case.core.scan_voices().unwrap();
    let done = end().await;
    assert!(
        done.ended == Some(ScanEnd::Done) && done.learned == 1 && done.found.named == 1,
        "{done:?}"
    );
}
