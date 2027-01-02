//! The two sound files of a meeting: 16 kHz, one channel, 16 bits.

use crate::{
    folders::is_linked,
    merge::{Channel, Epoch, Marker, Sync},
    repair::{self, Mismatch},
};
use openstyle_providers::js::round;
use rustix::fs::{FlockOperation, OFlags, flock};
use serde_json::{Map, Value, json};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub const RATE: u32 = 16_000;
pub const MIC: &str = "mic.wav";
pub const SYSTEM: &str = "system.wav";
/// The clock and the state of the recording.
pub const SYNC: &str = "sync.json";
/// More than 25 hours with two lines of the clock for each second. A larger file is not from a recording.
pub const LONGEST_SYNC: u64 = 16 << 20;
/// `system.wav` as it was before a repair.
pub const ORIGINAL: &str = "system.original.wav";
/// Not `.wav`, so that `repair_headers` never touches it.
pub const REPAIR: &str = "system.wav.repair-tmp";
const HEADER: usize = 44;
/// What a microphone, a Mac or a file can have. Another rate is a damaged header.
const RATES: std::ops::RangeInclusive<u32> = 8_000..=192_000;
/// The most bytes of one cut: half an hour of a track. No piece and no sample is near to it.
const LONGEST_CUT: u64 = 64 << 20;
/// The most bytes of a whole track: 25 hours. A recording stops after 24 hours at the latest
/// (`longest_meeting_hours`), and an import is shorter.
pub const LONGEST_TRACK: u64 = 25 * 3600 * 2 * RATE as u64;

fn header(rate: u32, bytes: u32) -> [u8; HEADER] {
    let mut out = [0; HEADER];
    let parts: [&[u8]; 13] = [
        b"RIFF",
        &(36u32.saturating_add(bytes)).to_le_bytes(),
        b"WAVE",
        b"fmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
        &rate.to_le_bytes(),
        &(rate * 2).to_le_bytes(),
        &2u16.to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &bytes.to_le_bytes(),
    ];
    out.copy_from_slice(&parts.concat());
    out
}

/// A file that grows while the meeting runs. Its header is right only after `finish`. After a crash,
/// `repair_headers` makes it right.
pub struct Track {
    file: File,
    waiting: Vec<u8>,
    written: u64,
}

impl Track {
    pub fn create(path: &Path) -> io::Result<Self> {
        let mut file = File::create_new(path)?;
        // Until the file closes, also after a crash: `is_live` sees it.
        flock(&file, FlockOperation::NonBlockingLockExclusive)?;
        file.write_all(&header(RATE, 0))?;
        Ok(Self {
            file,
            waiting: vec![],
            written: 0,
        })
    }

    pub fn push(&mut self, sound: &[u8]) {
        self.waiting.extend(sound);
    }

    pub fn push_silence(&mut self, samples: u64) {
        self.waiting
            .resize(self.waiting.len() + samples as usize * 2, 0);
    }

    pub fn samples(&self) -> u64 {
        (self.written + self.waiting.len() as u64) / 2
    }

    /// Writes all to the disk. After an error, the same sound goes to the same place the next time.
    pub fn flush(&mut self) -> io::Result<()> {
        if !self.waiting.is_empty() {
            self.file
                .write_all_at(&self.waiting, HEADER as u64 + self.written)?;
            self.written += self.waiting.len() as u64;
            self.waiting.clear();
            let _ = self.file.sync_data(); // the system has it already
        }
        Ok(())
    }

    pub fn finish(&mut self) -> io::Result<()> {
        self.flush()?;
        let bytes = u32::try_from(self.written).unwrap_or(u32::MAX);
        self.file.write_all_at(&header(RATE, bytes), 0)?;
        let _ = self.file.sync_all();
        Ok(())
    }
}

/// Never through a link, and only a file that has no other name: a second name can be at a place of another app.
fn existing(path: &Path, write: bool) -> io::Result<File> {
    // Without the second flag, a pipe would wait here for ever.
    let flags = (OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32;
    let mut options = File::options();
    let options = options.read(true).write(write).custom_flags(flags);
    let file = options.open(path)?;
    let about = file.metadata()?;
    match about.is_file() && about.nlink() == 1 {
        true => Ok(file),
        false => Err(io::Error::other("not a file of its own")),
    }
}

/// A recorder writes into this folder now, perhaps in another copy of the app.
pub fn is_live(folder: &Path) -> bool {
    let lock = |name| {
        let file = existing(&folder.join(name), false).ok()?;
        flock(&file, FlockOperation::NonBlockingLockExclusive).err()
    };
    [MIC, SYSTEM].into_iter().any(|name| lock(name).is_some())
}

/// After a crash: gives each sound file of a meeting the header for its real length. The longest one in
/// milliseconds, or `None` when there is none.
pub fn repair_headers(folder: &Path) -> io::Result<Option<i64>> {
    if is_linked(folder) {
        return Err(io::Error::other("a link in the folder of a meeting"));
    }
    let mut longest = None;
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "wav") {
            continue;
        }
        let file = existing(&path, true)?;
        let Some(bytes) = file.metadata()?.len().checked_sub(HEADER as u64) else {
            continue;
        };
        let whole = u32::try_from(bytes).unwrap_or(u32::MAX);
        file.write_all_at(&header(RATE, whole), 0)?;
        let ms = round(bytes as f64 / 2.0 / f64::from(RATE) * 1000.0) as i64;
        longest = longest.max(Some(ms));
    }
    Ok(longest)
}

#[derive(Debug, PartialEq)]
pub struct Sound {
    pub rate: u32,
    pub pcm: Vec<i16>,
}

/// A WAV file, with its place at the first sample.
pub struct Open {
    file: File,
    start: u64,
    pub rate: u32,
    /// Of the sound, and never more than the file has.
    pub bytes: u64,
    /// 16 kHz, a header of 44 bytes, and then only sound.
    pub plain: bool,
}

/// Opens a WAV file with one channel and 16 bits, also with other parts before the sound.
pub fn open(path: &Path) -> io::Result<Open> {
    let bad = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text);
    let mut file = existing(path, false)?;
    let mut start = [0; 12];
    file.read_exact(&mut start)?;
    if &start[..4] != b"RIFF" || &start[8..] != b"WAVE" {
        return Err(bad("not a WAV file"));
    }
    let mut format = None;
    loop {
        let mut part = [0; 8];
        file.read_exact(&mut part)
            .map_err(|_| bad("a WAV file without sound"))?;
        let size = u32::from_le_bytes([part[4], part[5], part[6], part[7]]);
        match &part[..4] {
            b"fmt " if size < 16 => return Err(bad("a WAV file with a short format")),
            b"fmt " => {
                let mut body = [0; 16];
                file.read_exact(&mut body)?;
                let two = |i: usize| u16::from_le_bytes([body[i], body[i + 1]]);
                let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                format = Some(((two(0), two(2), two(14)), rate));
                file.seek(SeekFrom::Current(
                    i64::from(size) - 16 + i64::from(size % 2),
                ))?;
            }
            b"data" => {
                let Some(((1, 1, 16), rate)) = format else {
                    return Err(bad("not one channel with 16 bits"));
                };
                if !RATES.contains(&rate) {
                    return Err(bad("a WAV file with a strange rate"));
                }
                // The size can be larger than the file, for example after a crash.
                let at = file.stream_position()?;
                let there = file.metadata()?.len().saturating_sub(at);
                return Ok(Open {
                    file,
                    start: at,
                    rate,
                    bytes: there.min(size.into()),
                    plain: rate == RATE && at == HEADER as u64 && there == u64::from(size),
                });
            }
            _ => _ = file.seek(SeekFrom::Current(i64::from(size) + i64::from(size % 2)))?,
        }
    }
}

impl Open {
    /// A WAV file with the sound between two times, as far as the track has it (`sliceWav`).
    pub fn cut(&mut self, start_ms: i64, end_ms: i64) -> io::Result<Vec<u8>> {
        let at = |ms: i64| {
            let sample = (ms.max(0) as f64 / 1000.0 * f64::from(self.rate)) as u64;
            sample.saturating_mul(2).min(self.bytes / 2 * 2)
        };
        let (from, to) = (at(start_ms), at(end_ms));
        let size = to.saturating_sub(from);
        if size > LONGEST_CUT {
            return Err(io::Error::other("this part of the sound is too long"));
        }
        let mut out = header(self.rate, size as u32).to_vec();
        out.resize(HEADER + size as usize, 0);
        self.file
            .read_exact_at(&mut out[HEADER..], self.start + from)?;
        Ok(out)
    }

    pub fn ms(&self) -> i64 {
        round(self.bytes as f64 / 2.0 / f64::from(self.rate) * 1000.0) as i64
    }
}

/// All samples of a file. A file that is too long is an error before it takes memory.
pub fn read(path: &Path) -> io::Result<Sound> {
    let open = open(path)?;
    if open.bytes > LONGEST_TRACK {
        return Err(io::Error::other("this sound is longer than 25 hours"));
    }
    let samples = (open.bytes / 2) as usize;
    let mut pcm: Vec<i16> = vec![];
    // The place for all of it, once. Without the memory it is an error, and the app goes on.
    pcm.try_reserve_exact(samples).map_err(io::Error::other)?;
    let (mut part, mut at) = (vec![0; 64 << 10], open.start);
    while pcm.len() < samples {
        let size = part.len().min((samples - pcm.len()) * 2);
        let part = &mut part[..size];
        open.file.read_exact_at(part, at)?;
        pcm.extend(part.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b)));
        at += size as u64;
    }
    let rate = open.rate;
    Ok(Sound { rate, pcm })
}

/// `from * up / down` samples for each `from` samples (`resample.ts`): a sinc filter with a Blackman
/// window.
pub fn resample(input: &[i16], up: u32, down: u32) -> Vec<i16> {
    const CROSSINGS: f64 = 12.0;
    use std::f64::consts::PI;
    let gcd = {
        let (mut a, mut b) = (up, down);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    let (up, down) = ((up / gcd) as usize, (down / gcd) as usize);
    let cutoff = 0.5 * (up as f64 / down as f64).min(1.0);
    let half = (CROSSINGS / (2.0 * cutoff)).ceil() as usize;
    let taps = 2 * half;
    // As a Float32Array: each step rounds to 32 bits.
    let mut bank = vec![0f32; up * taps];
    for (p, filter) in bank.chunks_mut(taps).enumerate() {
        let part = p as f64 / up as f64;
        let mut sum = 0.0;
        for (j, tap) in filter.iter_mut().enumerate() {
            let t = j as f64 - half as f64 + 1.0 - part;
            let x = 2.0 * cutoff * t;
            let sinc = if x == 0.0 {
                1.0
            } else {
                (PI * x).sin() / (PI * x)
            };
            let half = half as f64;
            let window = match t.abs() >= half {
                true => 0.0,
                false => 0.42 + 0.5 * (PI * t / half).cos() + 0.08 * (2.0 * PI * t / half).cos(),
            };
            *tap = (sinc * window) as f32;
            sum += sinc * window;
        }
        filter
            .iter_mut()
            .for_each(|tap| *tap = (f64::from(*tap) / sum) as f32);
    }
    let sample = |i: usize| {
        let at = i * down;
        let (first, filter) = (at / up, &bank[at % up * taps..][..taps]);
        // Before the start and after the end there is silence.
        let near = filter.iter().enumerate().filter_map(|(j, tap)| {
            let i = (first + 1 + j).checked_sub(half)?;
            Some(f64::from(*input.get(i)?) * f64::from(*tap))
        });
        // `as` keeps the value in the range.
        round(near.sum::<f64>()) as i16
    };
    (0..input.len() * up / down).map(sample).collect()
}

/// Makes a track of the Mac slower when it was recorded with a wrong rate, and says which one. The old
/// file stays next to it. `sync.json` is the last step, so after a crash all starts again from the old
/// file, and a second call does nothing.
pub fn repair_system(folder: &Path) -> io::Result<Option<Mismatch>> {
    if is_linked(folder) {
        return Ok(None);
    }
    let Some(mut journal) = journal(folder) else {
        return Ok(None);
    };
    let Some(plan) = repair::plan(&journal) else {
        return Ok(None);
    };
    let (system, original) = (folder.join(SYSTEM), folder.join(ORIGINAL));
    let source = if original.exists() {
        &original
    } else {
        &system
    };
    let Ok(old) = read(source) else {
        return Ok(None);
    };
    if journal.get("sampleRate").and_then(Value::as_u64) != Some(old.rate.into()) {
        return Ok(None);
    }
    let mut replaced = false;
    match slower(folder, &mut journal, plan, old, &mut replaced) {
        Ok(()) => Ok(Some(plan)),
        Err(e) => {
            // The files as they were, and a note for the page. Each step can fail too.
            let _ = fs::remove_file(folder.join(REPAIR));
            if (replaced || !system.exists()) && original.exists() {
                let _ = fs::rename(&original, &system);
            }
            if let Some(mut journal) = self::journal(folder) {
                let fault = json!({ "message": e.to_string(), "at": now_ms() });
                journal.insert("repairError".into(), fault);
                if let Err(e) = write_journal(folder, &journal) {
                    eprintln!("The fault of a repair was not saved: {e}");
                }
            }
            Err(e)
        }
    }
}

fn slower(
    folder: &Path,
    journal: &mut Map<String, Value>,
    plan: Mismatch,
    old: Sound,
    replaced: &mut bool,
) -> io::Result<()> {
    let (system, original) = (folder.join(SYSTEM), folder.join(ORIGINAL));
    let new = folder.join(REPAIR);
    let _ = fs::remove_file(&new); // of a repair that stopped half way
    let pcm = resample(&old.pcm, plan.from_rate, plan.to_rate);
    let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut file = File::create_new(&new)?;
    file.write_all(&header(old.rate, bytes.len() as u32))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    if !original.exists() {
        fs::rename(&system, &original)?;
    }
    fs::rename(&new, &system)?;
    *replaced = true;
    journal.remove("repairError");
    journal.insert("systemSamples".into(), pcm.len().into());
    let done = json!({
        "fromRate": plan.from_rate,
        "toRate": plan.to_rate,
        "factor": f64::from(plan.to_rate) / f64::from(plan.from_rate),
        "originalSystemSamples": old.pcm.len(),
        "repairedAt": now_ms(),
    });
    journal.insert("repair".into(), done);
    write_journal(folder, journal)
}

/// `sync.json` of this folder, when it is good.
pub fn journal(folder: &Path) -> Option<Map<String, Value>> {
    let file = existing(&folder.join(SYNC), false).ok()?;
    if file.metadata().ok()?.len() > LONGEST_SYNC {
        return None;
    }
    // The file can grow while this reads it.
    let mut text = vec![];
    file.take(LONGEST_SYNC).read_to_end(&mut text).ok()?;
    serde_json::from_slice(&text).ok()
}

/// The clock of both channels for `merge`. `None`: the folder has none, for example after an import.
pub fn sync(folder: &Path) -> Option<Sync> {
    let journal = Value::Object(journal(folder)?);
    let first = |key: &str, channel| {
        let t0_wallclock_ms = journal[key].as_f64()?;
        Some(Epoch {
            channel,
            t0_wallclock_ms,
        })
    };
    let marker = |m: &Value| {
        Some(Marker {
            channel: Channel::System,
            wallclock_ms: m["wallclockMs"].as_f64()?,
            total_samples: m["totalSamples"].as_f64()?,
        })
    };
    // With one clock for both, the channels cannot drift.
    let markers = journal["syncMarkers"]
        .as_array()
        .filter(|_| journal["sharedClock"] != true);
    Some(Sync {
        sample_rate: journal["sampleRate"].as_f64()?,
        epochs: [
            first("micT0", Channel::Mic),
            first("systemT0", Channel::System),
        ]
        .into_iter()
        .flatten()
        .collect(),
        sync_markers: markers.into_iter().flatten().filter_map(marker).collect(),
    })
}

/// Never half a file: a new one takes the place of the old one, and only when it is really on the disk.
pub fn write_journal(folder: &Path, journal: &impl serde::Serialize) -> io::Result<()> {
    let new = folder.join("sync.json.new");
    let text = serde_json::to_string_pretty(journal)?;
    let _ = fs::remove_file(&new); // of a crash, or a link
    let mut file = File::create_new(&new)?;
    file.write_all((text + "\n").as_bytes())?;
    file.sync_all()?;
    fs::rename(new, folder.join(SYNC))?;
    // The new name is in the folder, and that must be on the disk too.
    File::open(folder)?.sync_all()
}

pub fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| t.as_millis() as i64)
}
