//! The real helpers of the Electron app (apps/electron/native) under the supervisor.
//! Only modes that need no permission of macOS and change nothing on this Mac. Never here:
//! `macos-key-listener` (asks for a permission) and `macos-fast-paste` (types into the front app).

use openstyle_workers::{Event, Ready, Spec, StartError, Worker, run};
use std::{path::PathBuf, process::Command, time::Duration};
use tokio::{sync::mpsc::UnboundedReceiver, time::timeout};

const LIMIT: Duration = Duration::from_secs(20);

/// Each helper has one test, so two tests never compile the same file at the same time.
fn compile(name: &str, frameworks: &[&str]) -> PathBuf {
    let native = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../electron/native");
    let source = PathBuf::from(native).join(format!("{name}.swift"));
    let program = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let time = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).ok();
    if time(&program) <= time(&source) {
        let mut swiftc = Command::new("xcrun");
        swiftc.args(["swiftc", "-O", "-target", "arm64-apple-macos15.0"]);
        for framework in frameworks {
            swiftc.args(["-framework", framework]);
        }
        let out = swiftc.arg(&source).arg("-o").arg(&program).output();
        let out = out.expect("xcrun");
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{text}");
    }
    program
}

async fn ready(events: &mut UnboundedReceiver<Event>) -> u32 {
    loop {
        let event = timeout(LIMIT, events.recv()).await.expect("in time");
        if let Event::Ready { pid, .. } = event.expect("a running supervisor") {
            return pid;
        }
    }
}

/// `ps` also shows a zombie.
fn exists(pid: u32) -> bool {
    let ps = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output();
    !ps.unwrap().stdout.is_empty()
}

/// The helper that stays alive: start, crash, second start and stop.
#[tokio::test]
async fn click_watcher_lives_under_the_supervisor() {
    let mut spec = Spec::new(compile("macos-click-watcher", &["Cocoa"]), Ready::Output);
    spec.start_timeout = LIMIT;
    spec.restart_delay = Duration::from_millis(50);
    let (worker, mut events) = Worker::start(spec).await.unwrap();
    let first = ready(&mut events).await;
    let mut kill = Command::new("/bin/kill");
    assert!(
        kill.args(["-9", &first.to_string()])
            .status()
            .unwrap()
            .success()
    );
    let second = ready(&mut events).await;
    assert_ne!(first, second);
    assert!(!exists(first) && exists(second));
    let start = std::time::Instant::now();
    worker.stop().await;
    assert!(!exists(second), "no process and no zombie");
    assert!(start.elapsed() < Duration::from_secs(4), "no SIGKILL");
}

/// Reads the volume and never sets it. A Mac without an output device gives the error text.
#[tokio::test]
async fn output_volume_answers() {
    let program = compile("macos-output-volume", &["CoreAudio", "Foundation"]);
    answers(&program, &["get"], "volume", "output").await;
    let out = run(&program, &["nonsense"], LIMIT).await.unwrap();
    assert_eq!(out.status.code(), Some(1));
}

/// Asks for the state and never pauses. macOS can refuse the answer: then the error text.
#[tokio::test]
async fn media_control_answers() {
    let program = compile("macos-media-control", &["AppKit", "Foundation"]);
    answers(&program, &["status"], "playing", "playback status").await;
}

async fn answers(program: &PathBuf, args: &[&str], key: &str, refusal: &str) {
    let out = run(program, args, LIMIT).await.unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    if out.status.success() {
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        println!("{json}");
        assert!(!json[key].is_null(), "{json}");
    } else {
        println!("{error}");
        assert_eq!(out.status.code(), Some(1));
        assert!(error.contains(refusal), "{error}");
    }
}

/// Synthetic sound through the real conversion. It opens no device.
#[tokio::test]
async fn meeting_capture_passes_its_own_test() {
    let program = compile(
        "macos-meeting-capture",
        &["CoreAudio", "AudioToolbox", "AVFAudio", "Foundation"],
    );
    let out = run(&program, &["--self-test"], LIMIT).await.unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.contains("SELFTEST"), "{text}");
}

#[tokio::test]
async fn a_helper_without_an_answer_ends_at_the_limit() {
    let result = run("/bin/sleep", &["60"], Duration::from_millis(100)).await;
    assert!(matches!(result, Err(StartError::Timeout(_))));
}
