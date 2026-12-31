//! A false `macos-meeting-capture`. The file `capture.<n>` in its folder says what the start with the
//! number n does, and without it the file `capture`:
//!
//! - `good`: sound until SIGTERM, and then one last frame
//! - `crash <frames>`, `fault <frames> <line>`, `garbage <frames>`: a fault after so many frames
//! - `lost <frames>`: the microphone goes away
//! - `mute`: neither a line nor sound
//! - `stubborn`: as `good`, but it does not end after SIGTERM
//!
//! With `--list-devices` it prints the file `devices`.
//!
//! Each frame has 20 ms. A sample of the microphone is `n * 100 + 1`, one of the Mac `n * 100 + 2`, and
//! one of the last frame has 50 more.

use std::{fs, io::Write, path::Path, time::Duration};
use tokio::signal::unix::{SignalKind, signal};

pub async fn run(folder: &Path) {
    let mut term = signal(SignalKind::terminate()).expect("a signal");
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--list-devices"] {
        print!(
            "{}",
            fs::read_to_string(folder.join("devices")).unwrap_or_default()
        );
        return;
    }
    let calls = folder.join("calls");
    let mut log = fs::File::options().create(true).append(true).open(&calls);
    writeln!(log.as_mut().expect("calls"), "{}", args.join(" ")).expect("calls");
    let number = fs::read_to_string(&calls).expect("calls").lines().count();
    let own = fs::read_to_string(folder.join(format!("capture.{number}")));
    let mode = own.or_else(|_| fs::read_to_string(folder.join("capture")));
    let mode = mode.unwrap_or("good".into());
    let mut words = mode.trim().splitn(3, ' ');
    let mode = words.next().unwrap_or_default();
    let end: usize = words
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(usize::MAX);
    let send = |channel: u8, more: i16| {
        let own = number as i16 * 100 + more + if channel == b'M' { 1 } else { 2 };
        let sound = [own; 320].map(i16::to_le_bytes).concat();
        let frame = [&[channel][..], &(sound.len() as u32).to_le_bytes(), &sound].concat();
        let mut out = std::io::stdout().lock();
        out.write_all(&frame).and_then(|()| out.flush()).is_ok()
    };
    if mode != "mute" {
        eprintln!("DEVICE BuiltIn False microphone");
        if end > 0 {
            eprintln!("READY");
            eprintln!("SYNC 1000 0 0");
        }
    }
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    for frame in 0.. {
        tokio::select! {
            _ = tick.tick() => {}
            _ = term.recv(), if mode != "stubborn" => {
                if mode != "mute" {
                    send(b'M', 50);
                    send(b'S', 50);
                }
                return;
            }
        }
        if frame >= end {
            match mode {
                "crash" => std::process::exit(9),
                "fault" => {
                    eprintln!("{}", words.next().unwrap_or("ERR_START 1"));
                    std::process::exit(2);
                }
                "garbage" => _ = std::io::stdout().write_all(b"no frame"),
                "lost" if frame == end => eprintln!("ERR_MIC_LOST"),
                _ => {}
            }
        }
        if mode == "mute" {
            continue;
        }
        eprintln!("LEVEL 0.5");
        eprintln!("LEVEL_MIC 0.25");
        let mic = mode == "lost" && frame >= end || send(b'M', 0);
        if !(mic && send(b'S', 0)) {
            return;
        }
    }
}

/// A false `macos-calendar`. It writes its call into `calendar.calls` and prints the file `calendar`.
/// Without that file it does not answer.
pub async fn calendar(folder: &Path) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let calls = folder.join("calendar.calls");
    let mut log = fs::File::options().create(true).append(true).open(calls);
    writeln!(log.as_mut().expect("calls"), "{}", args.join(" ")).expect("calls");
    match fs::read_to_string(folder.join("calendar")) {
        Ok(text) => println!("{text}"),
        Err(_) => tokio::time::sleep(Duration::from_secs(30)).await,
    }
}

/// A false `ffmpeg`. It writes its arguments into `ffmpeg.calls`, and copies the file `sound` to the last
/// one. The file `ffmpeg.mode` can say `fail` or `wait`.
pub async fn ffmpeg(folder: &Path) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    fs::write(folder.join("ffmpeg.calls"), args.join("\n")).expect("calls");
    let mode = fs::read_to_string(folder.join("ffmpeg.mode")).unwrap_or_default();
    let to = args
        .last()
        .and_then(|a| a.strip_prefix("file:"))
        .expect("a file");
    if mode == "wait" {
        let id = std::process::id().to_string();
        fs::write(folder.join("ffmpeg.pid"), id).expect("a file");
        fs::write(to, "half").expect("a file");
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
    if mode == "fail" {
        std::process::exit(1);
    }
    fs::copy(folder.join("sound"), to).expect("a sound");
}
