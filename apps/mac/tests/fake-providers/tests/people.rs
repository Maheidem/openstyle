//! Persons and voices through the API of Swift, against the code of the Electron app on a copy of the same database.
//! Both do the same things in the same order. All names and voices are made.

mod common;

use common::Fake;
use openstyle_core::*;
use openstyle_meetings::{names::normalize, voices};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

/// The steps come one after the other.
fn now<T>(work: impl Future<Output = T>) -> T {
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(work))
}

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn pick<'t, T>(&mut self, from: &'t [T]) -> &'t T {
        &from[self.below(from.len())]
    }
}

const NAMES: [&str; 11] = [
    "Ana Souza",
    "ana souza",
    "Ana",
    "Søren Lind",
    "Søren",
    "Zoe",
    "Bartholomew",
    "Candidate",
    "Dora Lind",
    " Émile ",
    "Dora",
];
const MEETINGS: usize = 16;

fn pipe(mut command: Command, input: &str) -> String {
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = child.unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn sql(file: &Path, sql: &str) -> Vec<Value> {
    let mut command = Command::new("/usr/bin/sqlite3");
    command.args(["-json", "-cmd", ".timeout 5000"]).arg(file);
    let out = pipe(
        command,
        &format!("PRAGMA trusted_schema = ON; PRAGMA foreign_keys = ON;\n{sql}"),
    );
    serde_json::from_str(&out).unwrap_or_default()
}

struct Case {
    dir: tempfile::TempDir,
    core: Arc<OpenstyleCore>,
    file: PathBuf,
    copy: PathBuf,
}

/// Up to 40 seconds of sound. Some parts are almost silent.
fn wav(random: &mut Random) -> Vec<u8> {
    let parts: Vec<usize> = (0..4 + random.below(16))
        .map(|_| [20, 120, 190, 900][random.below(4)])
        .collect();
    let pcm = parts.iter().flat_map(|loud| {
        (0..32_000).map(move |i| ((i * 7_919) % (2 * loud + 1)) as i16 - *loud as i16)
    });
    let sound: Vec<u8> = pcm.flat_map(i16::to_le_bytes).collect();
    let size = sound.len() as u32;
    let mut wav = [
        &b"RIFF"[..],
        &(size + 36).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
    ]
    .concat();
    wav.extend(
        [
            &16_000u32.to_le_bytes()[..],
            &32_000u32.to_le_bytes(),
            &2u16.to_le_bytes(),
            &16u16.to_le_bytes(),
            b"data",
            &size.to_le_bytes(),
        ]
        .concat(),
    );
    wav.extend(sound);
    wav
}

/// A voice near one of five.
fn vector(random: &mut Random) -> String {
    let (center, noise) = (random.below(5), [0.05, 0.15, 0.3, 0.5][random.below(4)]);
    let all = (0..20).map(|i| {
        let own = if i % 5 == center { 1.0 } else { 0.1 };
        own + noise * (random.below(2001) as f64 / 1000.0 - 1.0)
    });
    let bytes = voices::to_bytes(&voices::unit(all).unwrap());
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Case {
    fn new(seed: u64) -> Self {
        Self::with(seed, Programs::default())
    }

    fn with(seed: u64, programs: Programs) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        let data = dir.path().join("data");
        let core = OpenstyleCore::new(
            data.to_string_lossy().into_owned(),
            vec0.into(),
            programs,
            Arc::new(NoSecrets),
        )
        .unwrap();
        let (file, copy) = (
            data.join("openstyle-native.sqlite"),
            dir.path().join("copy.db"),
        );
        let case = Self {
            dir,
            core,
            file,
            copy,
        };
        case.fill(&mut Random(seed * 7919));
        sql(
            &case.file,
            &format!("VACUUM INTO '{}';", case.copy.display()),
        );
        case
    }

    fn fill(&self, random: &mut Random) {
        let mut all = String::from(
            "BEGIN; INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('f1', 'Work', 1, 1), ('f2', 'art', 1, 1), ('f3', 'Álbum', 1, 1);",
        );
        if random.below(2) == 0 {
            all += "INSERT INTO settings (key, value) VALUES ('owner_name', 'Dora Lind');";
        }
        for m in 0..MEETINGS {
            let sound = self.dir.path().join(format!("data/meetings/m{m:02}"));
            let kind = random.below(4);
            if kind > 0 {
                fs::create_dir_all(&sound).unwrap();
                fs::write(sound.join("system.wav"), wav(random)).unwrap();
                if kind > 1 {
                    fs::write(sound.join("mic.wav"), "x").unwrap();
                }
            }
            let folder = ["NULL", "'f1'", "'f2'", "'f3'"][random.below(4)];
            let title = [
                "NULL",
                "''",
                "'Weekly plan'",
                "'Interview with Ana'",
                "'Entrevista'",
            ][random.below(5)];
            let guests: Vec<Value> = (0..random.below(4))
                .map(|_| json!({"name": random.pick(&NAMES), "email": "x@example.com"}))
                .collect();
            let status = ["transcribed", "summarized", "recorded"][random.below(3)];
            all += &format!(
                "INSERT INTO meetings (id, title, calendar_title, status, audio_dir, folder_id, started_at, duration_ms, created_at, calendar_attendees) VALUES ('m{m:02}', {title}, {}, '{status}', '{}', {folder}, {}, 3600000, 1, '{}');\n",
                ["NULL", "'Screening'", "'Ana and Dora'"][random.below(3)],
                sound.display(),
                1000 + m * 10,
                json!(guests)
            );
            for label in 1..=1 + random.below(3) {
                for s in 0..1 + random.below(3) {
                    all += &format!(
                        "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label) VALUES ('m{m}-{label}-{s}', 'm{m:02}', 'system', {}, {}, {}, 'Hello.', 'ok', '{label}');\n",
                        label * 10 + s,
                        s * 9000,
                        s * 9000 + 1000 + random.below(7000)
                    );
                }
                if random.below(8) > 0 {
                    let ms = [4_000, 9_000, 12_000, 31_000, 200_000, 900_000][random.below(6)];
                    all += &format!(
                        "INSERT INTO meeting_speaker_embeddings (meeting_id, speaker_label, embedding, speech_ms, created_at) VALUES ('m{m:02}', '{label}', X'{}', {ms}, 1);\n",
                        vector(random)
                    );
                }
                let name = random.pick(&NAMES);
                match random.below(6) {
                    0 => {
                        all += &format!(
                            "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, updated_at, confirmed_at) VALUES ('m{m:02}', '{label}', '{name}', 1, 1);\n"
                        )
                    }
                    1 => {
                        all += &format!(
                            "INSERT INTO meeting_speakers (meeting_id, speaker_label, suggested_name, suggested_kind, auto_confidence, updated_at) VALUES ('m{m:02}', '{label}', '{name}', 'name', 0.{}, 1);\n",
                            60 + random.below(30)
                        )
                    }
                    _ => {}
                }
            }
        }
        sql(&self.file, &(all + "COMMIT;"));
    }

    fn electron(&self, steps: &[Value]) -> Vec<Value> {
        let mut command = Command::new("node");
        command
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tools/electron-db/people.mjs"
            ))
            .arg(&self.copy)
            .env("TMPDIR", std::env::temp_dir());
        let steps: String = steps.iter().map(|s| format!("{s}\n")).collect();
        let out = pipe(command, &steps);
        let lines = out.lines().filter_map(|l| l.strip_prefix('\u{1e}'));
        lines.map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn id(&self, name: &str) -> String {
        let all = sql(&self.file, "SELECT id, name_norm FROM speaker_voiceprints");
        let found = all.iter().find(|p| p["name_norm"] == normalize(name));
        found.map_or("gone".into(), |p| p["id"].as_str().unwrap().into())
    }

    fn place(meeting: &str, label: &str) -> VoicePlace {
        VoicePlace {
            meeting: meeting.into(),
            title: None,
            started_at: None,
            folder: None,
            label: label.into(),
            speech_ms: 0,
            has_sound: false,
        }
    }

    /// One thing that a person can do, in this app. Gives the same for the Electron app.
    fn act(&self, random: &mut Random) -> Value {
        let core = &self.core;
        let mut somewhere = || {
            (
                format!("m{:02}", random.below(MEETINGS)),
                (1 + random.below(3)).to_string(),
            )
        };
        let (a, b, c) = (somewhere(), somewhere(), somewhere());
        let (name, other) = (*random.pick(&NAMES), *random.pick(&NAMES));
        let places = [a.clone(), b.clone(), c.clone()];
        let own: Vec<VoicePlace> = places.iter().map(|(m, l)| Self::place(m, l)).collect();
        // Who is the person at this Mac stays with the one who is left. The Electron app loses it.
        let owner = |name: &str| {
            now(self.core.people())
                .unwrap()
                .persons
                .iter()
                .any(|p| p.is_owner && p.id == self.id(name))
        };
        // Two persons never have the same name here, also not as another name. The Electron app makes a second person.
        let persons = now(self.core.people()).unwrap().persons;
        let has = |p: &Person, name: &str| {
            let all = p.aliases.iter().chain([&p.name]);
            all.map(|n| normalize(n)).any(|n| n == normalize(name))
        };
        let taken =
            |by: &str, name: &str| persons.iter().any(|p| p.id != self.id(by) && has(p, name));
        let known = persons.iter().find(|p| has(p, name));
        let act = random.below(17);
        let name = match act {
            0..=4 | 14 => known.map_or(name, |p| &p.name),
            _ => name,
        };
        match act {
            0..=3 => {
                let _ = core.confirm_voice(a.0.clone(), a.1.clone(), name.into());
                json!(["confirm", a, name])
            }
            4 => {
                core.confirm_voices(own, name.into()).unwrap();
                json!(["confirmAll", places, name])
            }
            5 => {
                core.refuse_voice(a.0.clone(), a.1.clone()).unwrap();
                json!(["refuse", a])
            }
            6 => {
                core.refuse_question(a.0.clone(), a.1.clone()).unwrap();
                json!(["refuseQuestion", a])
            }
            7 if random.below(3) == 0 => {
                core.voices_are_noise(own[..2].to_vec()).unwrap();
                json!(["noise", places[..2]])
            }
            8 if !taken(name, other) => {
                let _ = core.rename_person(self.id(name), other.into());
                json!(["rename", name, other])
            }
            9 if !taken(name, other) && !taken(name, "Annie") => {
                let _ = core.set_person_aliases(
                    self.id(name),
                    vec![other.into(), "Annie".into(), "annie ".into()],
                );
                json!(["aliases", name, [other, "Annie", "annie "]])
            }
            10 if !owner(name) => {
                let _ = core.merge_persons(self.id(name), self.id(other));
                json!(["merge", name, other])
            }
            11 if self.id(name) != "gone" && self.id(other) != "gone" => {
                core.persons_are_different(self.id(name), self.id(other))
                    .unwrap();
                json!(["different", name, other])
            }
            12 => {
                let _ = core.set_owner(Some(self.id(name)));
                json!(["owner", name, true])
            }
            13 if random.below(4) == 0 => {
                core.forget_person(self.id(name)).unwrap();
                json!(["forget", name])
            }
            14 => {
                let _ = core.name_speaker(a.0.clone(), a.1.clone(), Some(name.into()));
                json!(["name", a, name])
            }
            15 => {
                let _ = core.merge_speaker(a.0.clone(), a.1.clone(), Some(b.1.clone()));
                json!(["same", a, b.1])
            }
            _ => {
                now(core.find_known_voices()).unwrap();
                json!(["match"])
            }
        }
    }

    /// Without the ids and the times of this run.
    fn tables(file: &Path) -> Vec<Value> {
        const ALL: [&str; 6] = [
            "SELECT display_name, name_norm, aliases_json, is_owner, hex(embedding) AS vector, sample_count, total_speech_ms FROM speaker_voiceprints ORDER BY name_norm",
            "SELECT meeting_id, speaker_label, display_name, suggested_name, suggested_evidence, suggested_kind, merged_into, confirmed_at IS NULL AS open, auto_assigned, auto_source, auto_confidence FROM meeting_speakers ORDER BY 1, 2",
            "SELECT meeting_id, speaker_label, hex(embedding) AS vector, speech_ms, enrolled_at IS NULL AS new FROM meeting_speaker_embeddings ORDER BY 1, 2",
            "SELECT meeting_id, speaker_label FROM meeting_speaker_noise ORDER BY 1, 2",
            "SELECT r.meeting_id, r.speaker_label, p.name_norm FROM speaker_voiceprint_rejections r JOIN speaker_voiceprints p ON p.id = r.voiceprint_id ORDER BY 1, 2, 3",
            "SELECT min(a.name_norm, b.name_norm) AS x, max(a.name_norm, b.name_norm) AS y FROM voiceprint_pair_dismissals d JOIN speaker_voiceprints a ON a.id = d.vp_a JOIN speaker_voiceprints b ON b.id = d.vp_b ORDER BY 1, 2",
        ];
        ALL.iter().map(|q| json!(sql(file, q))).collect()
    }

    fn compare(&self, when: &str) -> usize {
        for (own, theirs) in Self::tables(&self.file)
            .iter()
            .zip(Self::tables(&self.copy))
        {
            let (own, theirs) = (own.as_array().unwrap(), theirs.as_array().unwrap());
            for (own, theirs) in own.iter().zip(theirs) {
                assert_eq!(own, theirs, "{when}");
            }
            assert_eq!(own.len(), theirs.len(), "{when}");
        }
        let own = now(self.core.people()).unwrap();
        let mut steps = vec![json!(["overview"])];
        steps.extend(own.persons.iter().map(|p| json!(["detail", p.name])));
        let theirs = self.electron(&steps);
        let (views, other) = (plain(&as_electron(&own)), plain(&clean(&theirs[0])));
        for (key, own) in views.as_object().unwrap() {
            assert_eq!(own, &other[key], "{when}: {key}");
        }
        for (person, theirs) in own.persons.iter().zip(&theirs[1..]) {
            let own = detail_as_electron(&now(self.core.person(person.id.clone())).unwrap());
            let theirs = clean_detail(theirs);
            for (key, own) in own.as_object().unwrap() {
                assert_eq!(
                    plain(own),
                    plain(&theirs[key]),
                    "{when}: {key} of {}",
                    person.name
                );
            }
        }
        own.persons.len()
    }
}

/// 1 and 1.0 are the same number.
fn plain(value: &Value) -> Value {
    match value {
        Value::Number(n) => json!(n.as_f64()),
        Value::Array(all) => all.iter().map(plain).collect(),
        Value::Object(all) => {
            Value::Object(all.iter().map(|(k, v)| (k.clone(), plain(v))).collect())
        }
        other => other.clone(),
    }
}

fn strength(s: VoiceStrength) -> &'static str {
    match s {
        VoiceStrength::Weak => "weak",
        VoiceStrength::Good => "good",
        VoiceStrength::Strong => "strong",
    }
}

fn person_as_electron(p: &Person) -> Value {
    json!({
        "displayName": p.name, "aliases": p.aliases, "isOwner": p.is_owner, "sampleCount": p.samples, "totalSpeechMs": p.speech_ms,
        "meetingCount": p.meetings, "strength": strength(p.strength), "hasAudioSample": p.has_sound, "lastSeenAt": p.last_seen_at,
    })
}

fn place_as_electron(p: &VoicePlace) -> Value {
    json!({
        "meetingId": p.meeting, "meetingTitle": p.title.clone().unwrap_or("Untitled meeting".into()), "startedAt": p.started_at,
        "folderName": p.folder, "speakerLabel": p.label, "hasAudio": p.has_sound,
    })
}

/// The two persons of a pair in the order of their names.
fn sorted_pair(a: &str, b: &str, likeness: f64, kind: &str) -> Value {
    json!([a.min(b), a.max(b), likeness, kind])
}

fn kind(same: bool) -> &'static str {
    if same {
        "likely_duplicate"
    } else {
        "similar_voice"
    }
}

fn sorted(mut all: Vec<Value>) -> Value {
    all.sort_by_key(|v| v.to_string());
    json!(all)
}

fn as_electron(p: &People) -> Value {
    let persons = p.persons.iter().map(|p| {
        let mut all = person_as_electron(p);
        all["folderNames"] = json!(p.folders);
        all
    });
    let questions = p.questions.iter().map(|q| {
        let mut all = place_as_electron(&q.place);
        all["suggestedName"] = json!(q.name);
        all["confidence"] = json!(q.likeness);
        all
    });
    let unknown = p.unknown.iter().map(|u| {
        let places = u.places.iter().map(|p| {
            let mut all = place_as_electron(p);
            all["speechMs"] = json!(p.speech_ms);
            all
        });
        json!({"meetingCount": u.places.len(), "totalSpeechMs": u.speech_ms, "folderNames": u.folders, "appearances": places.collect::<Vec<_>>()})
    });
    json!({
        "voiceprints": sorted(persons.collect()),
        "similarPairs": sorted(p.pairs.iter().map(|p| sorted_pair(&p.first_name, &p.second_name, p.likeness, kind(p.is_same))).collect()),
        "pendingSuggestions": questions.collect::<Vec<_>>(),
        "recurringUnknowns": unknown.collect::<Vec<_>>(),
        "unindexedMeetingCount": p.not_looked_at,
    })
}

fn without(value: &Value, keys: &[&str]) -> Value {
    let mut all = value.as_object().unwrap().clone();
    keys.iter().for_each(|k| _ = all.shift_remove(*k));
    json!(all)
}

fn clean(o: &Value) -> Value {
    let list = |key: &str| o[key].as_array().unwrap().clone();
    let pairs = list("similarPairs").into_iter().map(|p| {
        sorted_pair(
            p["sourceName"].as_str().unwrap(),
            p["targetName"].as_str().unwrap(),
            p["similarity"].as_f64().unwrap(),
            p["kind"].as_str().unwrap(),
        )
    });
    json!({
        "voiceprints": sorted(list("voiceprints").iter().map(|p| without(p, &["id", "updatedAt", "createdAt"])).collect()),
        "similarPairs": sorted(pairs.collect()),
        "pendingSuggestions": list("pendingSuggestions").iter().map(|p| without(p, &["source"])).collect::<Vec<_>>(),
        "recurringUnknowns": list("recurringUnknowns").iter().map(|p| without(p, &["clusterId"])).collect::<Vec<_>>(),
        "unindexedMeetingCount": o["unindexedMeetingCount"],
    })
}

fn detail_as_electron(d: &PersonDetail) -> Value {
    let meetings = d.meetings.iter().map(|m| {
        json!({
            "id": m.place.meeting, "title": m.place.title.clone().unwrap_or("Untitled meeting".into()), "startedAt": m.place.started_at,
            "durationMs": m.duration_ms, "folderName": m.place.folder, "speakerLabel": m.place.label, "hasAudio": m.place.has_sound,
            "speechMs": m.place.speech_ms, "sharePct": m.share, "confidence": m.likeness,
            "status": match m.state { NameState::Confirmed => "confirmed", NameState::Found => "auto", NameState::Asked => "suggested" },
        })
    });
    let mut all = person_as_electron(&d.person);
    all["firstSeenAt"] = json!(d.first_seen_at);
    all["avgSharePct"] = json!(d.average_share);
    all["folders"] = sorted(
        d.folders
            .iter()
            .map(|f| json!({"name": f.name, "meetingCount": f.meetings}))
            .collect(),
    );
    all["meetings"] = meetings.collect();
    all["similarPeople"] = sorted(d.similar.iter().map(|s| json!({"displayName": s.second_name, "similarity": s.likeness, "kind": kind(s.is_same)})).collect());
    all
}

fn clean_detail(d: &Value) -> Value {
    let mut all = d.clone();
    let list = |key: &str| d[key].as_array().unwrap().iter();
    all["folders"] = sorted(list("folders").map(|f| without(f, &["id"])).collect());
    all["meetings"] = list("meetings")
        .map(|m| without(m, &["folderId", "source"]))
        .collect();
    all["similarPeople"] = sorted(list("similarPeople").map(|s| without(s, &["id"])).collect());
    all
}

/// How each voice and each person sounds.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_samples_as_the_electron_app() {
    let (mut sounds, mut none) = (0, 0);
    for seed in 1..=8 {
        let case = Case::new(seed);
        // The names of some voices, and texts of other lengths: also none, and too long ones.
        let change = "UPDATE meeting_segments SET text = substr('A much longer text.', 1, (end_ms * 7) % 19), end_ms = start_ms + ((start_ms / 9000 + idx) * 3100) % 14000;";
        sql(&case.file, change);
        sql(&case.copy, change);
        let mut random = Random(seed * 53);
        let mut steps = vec![];
        for _ in 0..20 {
            steps.push(case.act(&mut random));
        }
        let acts = steps.len();
        let mut own = vec![];
        for m in 0..MEETINGS {
            for label in ["1", "2", "3"] {
                own.push(
                    case.core
                        .voice_sample(format!("m{m:02}"), label.into())
                        .await
                        .unwrap(),
                );
                steps.push(json!(["sample", format!("m{m:02}"), label]));
            }
        }
        for person in now(case.core.people()).unwrap().persons {
            own.push(case.core.person_sample(person.id).await.unwrap());
            steps.push(json!(["personSample", person.name]));
        }
        let theirs = case.electron(&steps);
        for ((own, theirs), step) in own.iter().zip(&theirs[acts..]).zip(&steps[acts..]) {
            assert_eq!(
                json!(own.as_ref().map(|o| base64(o))),
                *theirs,
                "{seed} {step}"
            );
            match own {
                Some(_) => sounds += 1,
                None => none += 1,
            }
        }
    }
    println!("{sounds} samples, {none} without one");
    assert!(sounds > 100 && none > 20);
}

fn base64(bytes: &[u8]) -> String {
    const ALL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let one = |c: &[u8]| {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        (0..4)
            .map(move |i| {
                if i <= c.len() {
                    ALL[(n >> (18 - 6 * i) & 63) as usize] as char
                } else {
                    '='
                }
            })
            .collect::<String>()
    };
    bytes.chunks(3).map(one).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_persons_as_the_electron_app() {
    let (mut most, mut done) = (0, std::collections::BTreeMap::<String, usize>::new());
    for seed in 1..=12 {
        let case = Case::new(seed);
        case.compare(&format!("{seed}: new"));
        let mut random = Random(seed * 31);
        for round in 0..6 {
            let steps: Vec<Value> = (0..8).map(|_| case.act(&mut random)).collect();
            case.electron(&steps);
            for s in &steps {
                *done.entry(s[0].as_str().unwrap().into()).or_default() += 1;
            }
            most =
                most.max(case.compare(&format!("{seed}, round {round}, after {}", json!(steps))));
        }
    }
    println!("up to {most} persons; {done:?}");
    assert!(most >= 5 && done.len() >= 13, "{most} {done:?}");
}

const PROFILES: &str = "SELECT p.name_norm, d.input_hash, d.role_summary, d.expertise_json, d.style_json, d.open_loops_theirs_json, d.open_loops_yours_json, d.user_notes, d.dismissed_keys_json, d.meeting_count_processed, d.generated_at IS NULL AS new FROM person_dossiers d JOIN speaker_voiceprints p ON p.id = d.voiceprint_id ORDER BY 1";

/// What a model writes about a person, and what the person at this Mac does with it.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_profiles_as_the_electron_app() {
    let fake = Fake::start();
    let (mut written, mut failed, mut hidden, mut alone, mut same) = (0, 0, 0, 0, 0);
    for seed in 1..=6 {
        let programs = Programs {
            false_cloud: Some(format!("{}/v1", fake.url)),
            ..Programs::default()
        };
        let case = Case::with(seed, programs);
        let server = case.core.add_server(fake.url.clone(), None).unwrap();
        let id = format!("server/{server}/notes");
        case.core
            .set_default_model(
                ModelKind::Llm,
                ModelChoice {
                    provider: "server".into(),
                    id,
                    name: "notes".into(),
                },
            )
            .unwrap();
        let mut texts = String::new();
        for m in 0..MEETINGS {
            if m % 3 > 0 {
                texts += &format!(
                    "INSERT INTO meeting_summaries (meeting_id, markdown, created_at) VALUES ('m{m:02}', '# Talk {m}\n\n{}', 1);",
                    "The plan  for the garden is ready. ".repeat(m)
                );
            }
            texts += &format!(
                "UPDATE meeting_segments SET text = text || ' ' || substr('{}', 1, 7 * idx), enhanced_text = CASE idx % 3 WHEN 0 THEN ' Better {m} ' END WHERE meeting_id = 'm{m:02}';",
                "one more word and then another ".repeat(12)
            );
        }
        sql(&case.file, &texts);
        let mut random = Random(seed * 101);
        for _ in 0..25 {
            let _ = case.core.confirm_voice(
                format!("m{:02}", random.below(MEETINGS)),
                (1 + random.below(3)).to_string(),
                (*random.pick(&NAMES)).into(),
            );
        }
        fs::remove_file(&case.copy).unwrap();
        sql(
            &case.file,
            &format!("VACUUM INTO '{}';", case.copy.display()),
        );
        let mut steps = vec![];
        for person in now(case.core.people()).unwrap().persons {
            let (id, name) = (person.id, person.name);
            let write = async || case.core.write_person_profile(id.clone()).await.is_ok();
            written += usize::from(write().await);
            steps.push(json!(["write", name]));
            let profile = case.core.person_profile(id.clone()).await.unwrap();
            failed += usize::from(profile.written_at.is_none());
            assert!(!profile.is_writing);
            // All names of this voice can be other ones by now.
            assert_eq!(profile.can_write, person.meetings > 0, "{profile:?}");
            for (section, key, items) in [
                (ProfileSection::Expertise, "expertise", &profile.expertise),
                (ProfileSection::Style, "style", &profile.style),
                (ProfileSection::Theirs, "openLoopsTheirs", &profile.theirs),
                (ProfileSection::Yours, "openLoopsYours", &profile.yours),
            ] {
                if let [first, second, ..] = &items[..] {
                    assert!(!first.meetings.is_empty());
                    case.core
                        .hide_profile_item(id.clone(), section, first.id.clone())
                        .unwrap();
                    steps.push(json!(["hide", name, key, first.id]));
                    case.core
                        .change_profile_item(
                            id.clone(),
                            section,
                            second.id.clone(),
                            "  My own   words ".into(),
                        )
                        .unwrap();
                    steps.push(json!(["change", name, key, second.id, "  My own   words "]));
                    hidden += 1;
                }
            }
            case.core
                .set_person_notes(id.clone(), "Likes tea.\n".into())
                .unwrap();
            steps.push(json!(["notes", name, "Likes tea.\n"]));
            // Again: the notes stay, and what went away does not come back.
            write().await;
            steps.push(json!(["write", name]));
        }
        // The Electron app asks only once. This app asks again after a fault, so it has more profiles.
        let results = case.electron(&steps);
        let lost = steps
            .iter()
            .zip(&results)
            .filter(|(s, r)| s[0] == "write" && *r == false);
        let lost: std::collections::HashSet<String> = lost
            .map(|(s, _)| normalize(s[1].as_str().unwrap()))
            .collect();
        alone += lost.len();
        let rows = |file: &Path| -> Vec<Value> {
            let all = sql(file, PROFILES).into_iter();
            all.filter(|r| !lost.contains(r["name_norm"].as_str().unwrap()))
                .collect()
        };
        let (own, theirs) = (rows(&case.file), rows(&case.copy));
        same += own.len();
        for (own, theirs) in own.iter().zip(&theirs) {
            // Without a meeting, this app has no text, and the Electron app has an old one.
            let empty = theirs["meeting_count_processed"] == 0;
            for (key, own) in own.as_object().unwrap() {
                if empty && key == "new" {
                    assert_eq!(own, 1);
                    continue;
                }
                assert_eq!(
                    own, &theirs[key],
                    "{seed}: {key} of {}",
                    theirs["name_norm"]
                );
            }
        }
        assert_eq!(own.len(), theirs.len());
    }
    println!(
        "{written} written, {failed} failed, {hidden} changed sections, {alone} only here, {same} compared"
    );
    assert!(hidden > 15 && same > 15 && alone < same);
}

/// What this app does and the Electron app does not.
#[tokio::test(flavor = "multi_thread")]
async fn only_here() {
    let case = Case::new(1);
    let add = |id: &str, owner: u8| {
        format!(
            "INSERT INTO speaker_voiceprints (id, display_name, name_norm, embedding, sample_count, total_speech_ms, is_owner, updated_at, created_at) VALUES ('{id}', '{id}', '{id}', X'0000803f', 1, 40000, {owner}, 1, 1);"
        )
    };
    sql(
        &case.file,
        &format!(
            "DELETE FROM speaker_voiceprints; {} {}",
            add("me", 1),
            add("other", 0)
        ),
    );
    case.core
        .merge_persons("me".into(), "other".into())
        .unwrap();
    let left = case.core.people().await.unwrap().persons;
    assert!(
        left.len() == 1 && left[0].is_owner && left[0].name == "other",
        "{left:?}"
    );

    // A new name takes no meeting away.
    sql(
        &case.file,
        "UPDATE meeting_speakers SET display_name = 'other', confirmed_at = 1 WHERE rowid IN (SELECT rowid FROM meeting_speakers LIMIT 2);",
    );
    let before = case.core.people().await.unwrap().persons.remove(0);
    case.core
        .rename_person(before.id.clone(), "Another name".into())
        .unwrap();
    let after = case.core.people().await.unwrap().persons.remove(0);
    assert!(
        before.meetings > 0 && after.meetings == before.meetings,
        "{before:?} {after:?}"
    );
    assert!(after.name == "Another name" && after.aliases.contains(&"other".to_owned()));

    // The sound of a folder that is not of this app is never opened.
    let texts = sql(
        &case.file,
        "SELECT m.id, m.audio_dir, s.speaker_label FROM meetings m JOIN meeting_segments s ON s.meeting_id = m.id WHERE s.speaker_label IS NOT NULL ORDER BY 1, 3",
    );
    let sounds = async |row: &Value| {
        let text = |key: &str| row[key].as_str().unwrap().to_owned();
        case.core
            .voice_sample(text("id"), text("speaker_label"))
            .await
            .unwrap()
            .is_some()
    };
    let mut with = None;
    for row in &texts {
        if sounds(row).await {
            with = Some(row);
            break;
        }
    }
    let row = with.expect("a meeting with a sound");
    let away = case.dir.path().join("away");
    fs::rename(row["audio_dir"].as_str().unwrap(), &away).unwrap();
    sql(
        &case.file,
        &format!(
            "UPDATE meetings SET audio_dir = '{}' WHERE id = {};",
            away.display(),
            row["id"].to_string().replace('"', "'")
        ),
    );
    assert!(!sounds(row).await);
    // And nobody hears that there is one.
    let of_row = |p: &VoicePlace| row["id"] == p.meeting.as_str();
    sql(
        &case.file,
        &format!(
            "INSERT OR REPLACE INTO meeting_speakers (meeting_id, speaker_label, display_name, updated_at) VALUES ('{}', '{}', 'Another name', 1);",
            row["id"].as_str().unwrap(),
            row["speaker_label"].as_str().unwrap()
        ),
    );
    let detail = case.core.person(after.id.clone()).await.unwrap();
    let places: Vec<&VoicePlace> = detail.meetings.iter().map(|m| &m.place).collect();
    assert!(away.join("system.wav").exists());
    assert!(
        places.iter().any(|p| of_row(p)) && places.iter().all(|p| !of_row(p) || !p.has_sound),
        "{places:?}"
    );
}

/// Two persons never have the same name, also not as another name.
#[tokio::test(flavor = "multi_thread")]
async fn one_name_for_one_person() {
    let case = Case::new(1);
    sql(
        &case.file,
        "DELETE FROM speaker_voiceprints; DELETE FROM meeting_speakers; UPDATE meeting_speaker_embeddings SET speech_ms = 40000;",
    );
    let voices = sql(
        &case.file,
        "SELECT meeting_id, speaker_label FROM meeting_speaker_embeddings ORDER BY 1, 2",
    );
    let confirm = |at: usize, name: &str| {
        let text = |key: &str| voices[at][key].as_str().unwrap().to_owned();
        let learned =
            case.core
                .confirm_voice(text("meeting_id"), text("speaker_label"), name.into());
        learned.unwrap()
    };
    let persons = || now(case.core.people()).unwrap().persons;
    confirm(0, "Ana");
    let ana = persons()[0].id.clone();
    case.core
        .rename_person(ana.clone(), "Ana Souza".into())
        .unwrap();
    // The same voice, so the app learns it.
    sql(
        &case.file,
        "UPDATE meeting_speaker_embeddings SET embedding = (SELECT embedding FROM speaker_voiceprints);",
    );
    confirm(1, " ANA ");
    let all = persons();
    assert!(
        all.len() == 1 && all[0].name == "Ana Souza" && all[0].aliases == ["Ana"],
        "{all:?}"
    );
    assert_eq!(all[0].meetings, 2);
    confirm(2, "Zoe");
    let zoe = persons().into_iter().find(|p| p.name == "Zoe").unwrap().id;
    let refused = |done: Result<(), CoreError>| done.unwrap_err().to_string();
    let rename = |name: &str| case.core.rename_person(zoe.clone(), name.into());
    let aliases = |id: &str, all: &[&str]| {
        let all = all.iter().map(|a| (*a).to_owned()).collect();
        case.core.set_person_aliases(id.into(), all)
    };
    assert!(refused(rename("ana")).contains("with this name already"));
    assert!(refused(aliases(&zoe, &["Zoe L.", "ana souza"])).contains("has this name already"));
    assert!(refused(aliases(&zoe, &["Ana"])).contains("has this name already"));
    assert!(refused(aliases(&ana, &["Ana", "ZOE"])).contains("has this name already"));
    aliases(&zoe, &["Zoe L."]).unwrap();
    rename("Zoe Lima").unwrap();
    // The own other names are no problem.
    case.core.rename_person(ana.clone(), "Ana".into()).unwrap();
    // An old database can have a name two times. The person can still take it away.
    sql(
        &case.file,
        &format!(
            "UPDATE speaker_voiceprints SET aliases_json = '[\"Zoe Lima\",\"A\"]' WHERE id = '{ana}';"
        ),
    );
    aliases(&ana, &["Zoe Lima"]).unwrap();
    aliases(&ana, &[]).unwrap();
}

/// The own notes stay, an item comes back, and a text about nobody is not saved.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_profile_keeps() {
    let fake = Fake::start();
    let programs = Programs {
        false_cloud: Some(format!("{}/v1", fake.url)),
        ..Programs::default()
    };
    let case = Case::with(1, programs);
    let server = case.core.add_server(fake.url.clone(), None).unwrap();
    let model = |name: &str| {
        let choice = ModelChoice {
            provider: "server".into(),
            id: format!("server/{server}/{name}"),
            name: name.into(),
        };
        case.core.set_default_model(ModelKind::Llm, choice).unwrap();
    };
    model("notes");
    let items = r#"[{"id":"a","text":"First","meetingIds":["m00"]},{"id":"b","text":"Second","meetingIds":["gone"]},{"id":"c","text":"Third","meetingIds":[]}]"#;
    let mut add = String::from("DELETE FROM speaker_voiceprints; DELETE FROM meeting_speakers;");
    for (id, notes) in [
        ("one", "Likes tea."),
        ("two", " Calls on Friday.\n"),
        ("three", ""),
    ] {
        add += &format!(
            "INSERT INTO speaker_voiceprints (id, display_name, name_norm, embedding, sample_count, total_speech_ms, updated_at, created_at) VALUES ('{id}', '{id}', '{id}', X'0000803f', 1, 40000, 1, 1);
             INSERT INTO person_dossiers (voiceprint_id, input_hash, role_summary, theirs, user_notes, dismissed_keys_json, meeting_count_processed, generated_at, updated_at) VALUES ('{id}', 'old', 'Leads {id}.', '{items}', '{notes}', '[\"old\"]', 3, 1, 1);"
        );
    }
    sql(
        &case.file,
        &add.replace(" theirs,", " open_loops_theirs_json,"),
    );
    let core = &case.core;
    let profile = async |id: &str| core.person_profile(id.into()).await.unwrap();
    let row = || {
        sql(
            &case.file,
            "SELECT open_loops_theirs_json AS items, dismissed_keys_json AS gone FROM person_dossiers WHERE voiceprint_id = 'one'",
        )
    };

    // Away and back: all is as before, also the order and a meeting that is gone.
    let before = row();
    for at in 0..3 {
        let item = profile("one").await.theirs[at].id.clone();
        let hidden = core
            .hide_profile_item("one".into(), ProfileSection::Theirs, item.clone())
            .unwrap();
        assert_eq!(profile("one").await.theirs.len(), 2);
        core.show_profile_item("one".into(), ProfileSection::Theirs, hidden.clone())
            .unwrap();
        assert_eq!(row(), before, "{item}");
        // Two times is not two items.
        core.show_profile_item("one".into(), ProfileSection::Theirs, hidden)
            .unwrap();
        assert_eq!(row(), before, "{item}");
    }

    // The notes of both, and the profile of the one that stays.
    core.merge_persons("two".into(), "one".into()).unwrap();
    let both = profile("one").await;
    assert_eq!(both.notes, "Likes tea.\n\nCalls on Friday.");
    assert_eq!((&*both.role, both.theirs.len()), ("Leads one.", 3));
    core.merge_persons("three".into(), "one".into()).unwrap();
    assert_eq!(profile("one").await.notes, both.notes);
    sql(
        &case.file,
        "INSERT INTO speaker_voiceprints (id, display_name, name_norm, embedding, sample_count, total_speech_ms, updated_at, created_at) VALUES ('new', 'new', 'new', X'0000803f', 1, 40000, 1, 1);",
    );
    core.merge_persons("one".into(), "new".into()).unwrap();
    let new = profile("new").await;
    assert!(new.notes == both.notes && new.written_at.is_none() && new.role.is_empty());
    // A small change does not cut long notes of two persons.
    let long = "x".repeat(4_000);
    core.set_person_notes("new".into(), format!("{long}y"))
        .unwrap();
    assert_eq!(profile("new").await.notes, long);
    sql(
        &case.file,
        &format!("UPDATE person_dossiers SET user_notes = '{long}{long}';"),
    );
    core.set_person_notes("new".into(), format!("z{long}"))
        .unwrap();
    assert_eq!(profile("new").await.notes.len(), 4_001);

    // No meeting says anything any more.
    sql(
        &case.file,
        &format!(
            "UPDATE person_dossiers SET role_summary = 'Old.', open_loops_theirs_json = '{items}', generated_at = 1, user_notes = 'Mine.';"
        ),
    );
    let old = profile("new").await;
    assert!(old.is_old && old.can_write, "{old:?}");
    core.write_person_profile("new".into()).await.unwrap();
    let empty = profile("new").await;
    assert!(
        empty.role.is_empty()
            && empty.theirs.is_empty()
            && empty.notes == "Mine."
            && empty.written_at.is_none()
            && !empty.is_old
            && !empty.can_write,
        "{empty:?}"
    );
    let rows = sql(
        &case.file,
        "SELECT meeting_count_processed AS n, dismissed_keys_json AS gone FROM person_dossiers",
    );
    assert!(rows.len() == 1 && rows[0]["n"] == 0, "{rows:?}");

    // The person goes away while a model writes.
    sql(
        &case.file,
        "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, confirmed_at, updated_at) VALUES ('m00', '1', 'new', 1, 1); INSERT OR REPLACE INTO meeting_summaries (meeting_id, markdown, created_at) VALUES ('m00', 'A plan.', 1);",
    );
    let (mut ended, mut seen) = (None, vec![]);
    // The false model does not always give a good answer. Then there is nothing to save.
    model("notes-700");
    for n in 1..20 {
        let text = "The plan for the garden is ready. ".repeat(n);
        sql(
            &case.file,
            &format!("UPDATE meeting_summaries SET markdown = '{text}' WHERE meeting_id = 'm00';"),
        );
        let other = core.clone();
        let work = tokio::spawn(async move { other.write_person_profile("new".into()).await });
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        assert!(!work.is_finished());
        sql(
            &case.file,
            "PRAGMA foreign_keys = ON; DELETE FROM speaker_voiceprints;",
        );
        let end = work.await.unwrap().unwrap_err().to_string();
        let run = sql(
            &case.file,
            "SELECT status FROM llm_runs ORDER BY rowid DESC LIMIT 1",
        );
        assert_eq!(run[0]["status"], "failed", "{end}");
        assert!(sql(&case.file, "SELECT * FROM person_dossiers").is_empty());
        seen.push(end.clone());
        if end.contains("not there any more") {
            ended = Some(end);
            break;
        }
        sql(
            &case.file,
            "INSERT INTO speaker_voiceprints (id, display_name, name_norm, embedding, sample_count, total_speech_ms, updated_at, created_at) VALUES ('new', 'new', 'new', X'0000803f', 1, 40000, 1, 1);",
        );
    }
    assert!(ended.is_some(), "{seen:?}");
}

/// After a new summary, a model writes about the persons who were there. Only when something changed, and only when the
/// person at this Mac wants it.
#[tokio::test(flavor = "multi_thread")]
async fn a_profile_that_comes_by_itself() {
    let fake = Fake::start();
    let programs = Programs {
        false_cloud: Some(format!("{}/v1", fake.url)),
        ..Programs::default()
    };
    let case = Case::with(2, programs);
    let server = case.core.add_server(fake.url.clone(), None).unwrap();
    let id = format!("server/{server}/notes");
    case.core
        .set_default_model(
            ModelKind::Llm,
            ModelChoice {
                provider: "server".into(),
                id,
                name: "notes".into(),
            },
        )
        .unwrap();
    sql(
        &case.file,
        "DELETE FROM speaker_voiceprints; DELETE FROM meeting_speakers; DELETE FROM speaker_voiceprint_rejections; UPDATE meetings SET status = 'transcribed', folder_id = NULL; UPDATE meeting_speaker_embeddings SET speech_ms = 40000;",
    );
    let voices = sql(
        &case.file,
        "SELECT meeting_id, speaker_label FROM meeting_speaker_embeddings ORDER BY 1, 2",
    );
    let place = |at: usize| {
        (
            voices[at]["meeting_id"].as_str().unwrap().to_owned(),
            voices[at]["speaker_label"].as_str().unwrap().to_owned(),
        )
    };
    let (here, other) = (
        place(0),
        (1..).map(place).find(|p| p.0 != place(0).0).unwrap(),
    );
    for ((meeting, label), name) in [(&here, "Ana Souza"), (&other, "Zoe")] {
        assert_eq!(
            case.core
                .confirm_voice(meeting.clone(), label.clone(), name.into())
                .unwrap(),
            VoiceLearned::Learned
        );
    }
    let runs = || {
        sql(
            &case.file,
            "SELECT p.display_name, r.started_by, r.status FROM llm_runs r JOIN speaker_voiceprints p ON p.id = r.scope_id WHERE r.scope = 'person' ORDER BY r.rowid",
        )
    };
    let summarize = async || {
        case.core.summarize_meeting(here.0.clone()).unwrap();
        while case.core.meeting_job(here.0.clone()).is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
    };
    case.core
        .set_setting("people_dossier_auto_enabled".into(), Some("false".into()))
        .unwrap();
    summarize().await;
    assert!(runs().is_empty(), "the person does not want it");
    case.core
        .set_setting("people_dossier_auto_enabled".into(), None)
        .unwrap();
    summarize().await;
    let first = runs();
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(
        (&first[0]["display_name"], &first[0]["started_by"]),
        (&json!("Ana Souza"), &json!("auto")),
        "only who was there"
    );
    let done = first[0]["status"] == "succeeded";
    summarize().await;
    // The false model gives the same summary again, so nothing changed for a profile that is there.
    assert_eq!(runs().len(), if done { 1 } else { 2 }, "{:?}", runs());
}

/// The same with a real model on the fictional meetings of the old chat eval, in both engines. By hand, with the GPU
/// lock, as `real_texts` in `folders.rs`. It prints the texts, for a person to read.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the real worker, a real model and the GPU"]
async fn real_profiles() {
    const ID: &str = "gemma-4-e2b-qat-4bit";
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let dir = tempfile::tempdir().unwrap();
    let programs = Programs {
        mlx_worker: Some(var("OPENSTYLE_REAL_WORKER")),
        hf_home: Some(var("OPENSTYLE_REAL_HF_HOME")),
        ..Programs::default()
    };
    let vec0 = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
    );
    let data = dir.path().join("data").to_string_lossy().into_owned();
    let core = OpenstyleCore::new(data, vec0.into(), programs, Arc::new(NoSecrets)).unwrap();
    let file = dir.path().join("data/openstyle-native.sqlite");
    let mut corpus = Command::new("node");
    corpus
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/electron-db/chat-corpus.mjs"
        ))
        .arg(&file)
        .env("TMPDIR", std::env::temp_dir());
    pipe(corpus, "");
    let model = ModelChoice {
        provider: "local-mlx-llm".into(),
        id: format!("local-mlx-llm/{ID}"),
        name: ID.into(),
    };
    core.set_default_model(ModelKind::Llm, model).unwrap();
    // The persons with the most meetings.
    let names = sql(
        &file,
        "SELECT display_name AS name, COUNT(DISTINCT meeting_id) AS n FROM meeting_speakers WHERE display_name IS NOT NULL GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT 6",
    );
    for (at, row) in names.iter().enumerate() {
        let name = row["name"].as_str().unwrap();
        let add = format!(
            "INSERT INTO speaker_voiceprints (id, display_name, name_norm, embedding, sample_count, total_speech_ms, is_owner, updated_at, created_at) VALUES ('p{at}', '{name}', '{}', X'0000803f', 1, 40000, {}, 1, 1);",
            normalize(name),
            u8::from(at == 0)
        );
        sql(&file, &add);
    }
    let copy = dir.path().join("copy.db");
    sql(&file, &format!("VACUUM INTO '{}';", copy.display()));
    let case = Case {
        dir,
        core,
        file,
        copy,
    };
    let mut steps = vec![];
    for (at, row) in names.iter().enumerate() {
        let began = std::time::Instant::now();
        let written = case.core.write_person_profile(format!("p{at}")).await;
        let p = case.core.person_profile(format!("p{at}")).await.unwrap();
        println!(
            "== {row}, {:.1?}, {written:?}\n  {}",
            began.elapsed(),
            p.role
        );
        for (title, items) in [
            ("knows", p.expertise),
            ("style", p.style),
            ("has to do", p.theirs),
            ("you", p.yours),
        ] {
            for i in items {
                println!(
                    "  {title}: {} {:?}",
                    i.text,
                    i.meetings.iter().map(|m| &m.id).collect::<Vec<_>>()
                );
            }
        }
        steps.push(json!(["write", row["name"]]));
    }
    let end = case.core.clone();
    tokio::task::spawn_blocking(move || end.stop())
        .await
        .unwrap();
    println!("ELECTRON {:?}", case.electron(&steps));
    let (own, theirs) = (sql(&case.file, PROFILES), sql(&case.copy, PROFILES));
    let same = own.iter().filter(|o| theirs.contains(o)).count();
    println!(
        "{} profiles here, {} there, {same} the same",
        own.len(),
        theirs.len()
    );
    let differ = own.iter().zip(&theirs).filter(|(a, b)| a != b);
    differ.for_each(|(a, b)| println!("DIFFERENT\n{a}\n{b}"));
}
