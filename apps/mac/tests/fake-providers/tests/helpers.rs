//! The hotkeys, the paste and the sound of other apps, with false helpers.

mod common;

use openstyle_core::{CoreError, HeldSound, Helpers, HotkeyListener};
use std::{
    fs,
    io::Write,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

struct Folder(tempfile::TempDir);

impl Folder {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        for name in [
            "key-listener",
            "fast-paste",
            "output-volume",
            "media-control",
        ] {
            let to = folder.path().join(format!("macos-{name}"));
            std::os::unix::fs::symlink(common::PROGRAM, to).unwrap();
        }
        Self(folder)
    }
    fn helpers(&self) -> Arc<Helpers> {
        Helpers::new(self.0.path().to_string_lossy().into())
    }
    fn put(&self, name: &str, text: &str) {
        fs::write(self.0.path().join(name), text).unwrap();
    }
    fn say(&self, lines: &str) {
        let mut file = fs::OpenOptions::new();
        let file = file
            .create(true)
            .append(true)
            .open(self.0.path().join("keys"));
        writeln!(file.unwrap(), "{lines}").unwrap();
    }
    fn calls(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.0.path().join("calls")).unwrap_or_default();
        calls.lines().map(Into::into).collect()
    }
}

#[derive(Default)]
struct Heard(Mutex<Vec<String>>);

impl HotkeyListener for Heard {
    fn down(&self) {
        self.0.lock().unwrap().push("down".into());
    }
    fn up(&self) {
        self.0.lock().unwrap().push("up".into());
    }
    fn fault(&self, text: Option<String>) {
        self.0.lock().unwrap().push(text.unwrap_or("works".into()));
    }
}

impl Heard {
    fn wait(&self, expected: &[&str]) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            if *self.0.lock().unwrap() == expected {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{:?}, not {expected:?}", self.0.lock().unwrap());
    }
}

#[test]
fn a_hotkey_from_the_helper_to_the_app() {
    let (folder, heard) = (Folder::new(), Arc::new(Heard::default()));
    let hotkey = folder.helpers().listen("Control+Alt".into(), heard.clone());
    heard.wait(&["works"]);
    folder.say("FLAGS:control\nFLAGS:control,option");
    heard.wait(&["works", "down"]);
    // The helper dies while the keys are down. The app must not record for ever.
    folder.say("crash");
    heard.wait(&["works", "down", "up"]);
    folder.put("keys", "");
    heard.wait(&["works", "down", "up", "works"]);
    folder.say("FLAGS:control,option\nFLAGS:");
    heard.wait(&["works", "down", "up", "works", "down", "up"]);
    hotkey.stop();
    assert_eq!(folder.calls(), ["key-listener Control+Alt"; 2]);
    folder.say("FLAGS:control,option");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(heard.0.lock().unwrap().len(), 6, "nothing after the stop");
}

#[test]
fn fn_alone_and_with_another_key() {
    let (folder, heard) = (Folder::new(), Arc::new(Heard::default()));
    let _hotkey = folder.helpers().listen("Fn".into(), heard.clone());
    heard.wait(&["works"]);
    folder.say("FN_DOWN\nFLAGS:command\nFLAGS:\nFN_UP");
    std::thread::sleep(Duration::from_millis(150));
    heard.wait(&["works"]);
    folder.say("FN_DOWN");
    heard.wait(&["works", "down"]);
    folder.say("FN_UP");
    heard.wait(&["works", "down", "up"]);
}

#[test]
fn a_helper_that_does_not_start_is_told() {
    let (folder, heard) = (Folder::new(), Arc::new(Heard::default()));
    folder.put("broken", "no event tap");
    let hotkey = folder
        .helpers()
        .listen("MouseButton4".into(), heard.clone());
    let start = Instant::now();
    while heard.0.lock().unwrap().is_empty() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(heard.0.lock().unwrap()[0].contains("no event tap"));
    let start = Instant::now();
    hotkey.stop();
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "it does not wait for the next try"
    );
    assert_eq!(folder.calls(), ["key-listener MouseButton4 MouseButton4"]);
}

#[tokio::test]
async fn paste_and_its_errors() {
    let folder = Folder::new();
    let helpers = folder.helpers();
    helpers.paste().await.unwrap();
    assert_eq!(folder.calls(), ["fast-paste v"]);
    folder.put("broken", "permission");
    assert!(
        matches!(helpers.paste().await, Err(CoreError::Setup { text }) if text.contains("Accessibility"))
    );
    folder.put("broken", "no key");
    let text = "no key".into();
    assert_eq!(helpers.paste().await, Err(CoreError::Helper { text }));
}

#[tokio::test]
async fn the_sound_comes_back_as_it_was() {
    let folder = Folder::new();
    let helpers = folder.helpers();
    helpers.hold_sound(HeldSound::Pause).await;
    helpers.hold_sound(HeldSound::Pause).await; // a second dictation: the old volume stays known
    let mut calls = folder.calls();
    calls.sort();
    assert_eq!(
        calls,
        [
            "media-control pause",
            "output-volume get",
            "output-volume set 0.15 7"
        ]
    );
    helpers.release_sound().await;
    helpers.release_sound().await;
    assert_eq!(
        folder.calls()[3..],
        ["output-volume set 0.8 7", "media-control resume"]
    );
    // Already quiet: nothing to change, and the media goes on.
    folder.put("volume", "0.1");
    helpers.hold_sound(HeldSound::Duck).await;
    helpers.release_sound().await;
    assert_eq!(
        folder.calls()[5..],
        ["output-volume get", "output-volume set 0.1 7"]
    );
}

/// The person lets the key go before the volume is down.
#[tokio::test(flavor = "multi_thread")]
async fn a_release_waits_for_the_hold_before_it() {
    let folder = Folder::new();
    let helpers = folder.helpers();
    let hold = {
        let helpers = helpers.clone();
        tokio::spawn(async move { helpers.hold_sound(HeldSound::Duck).await })
    };
    tokio::time::sleep(Duration::from_millis(1)).await;
    helpers.release_sound().await;
    hold.await.unwrap();
    helpers.release_sound().await;
    assert_eq!(folder.calls().last().unwrap(), "output-volume set 0.8 7");
}

/// The volume must not stay low because a helper failed one time.
#[tokio::test]
async fn a_failed_give_back_is_not_forgotten() {
    let folder = Folder::new();
    let helpers = folder.helpers();
    helpers.hold_sound(HeldSound::Pause).await;
    folder.put("broken", "no device");
    helpers.release_sound().await;
    let tries = folder.calls();
    let count = |call: &str| tries.iter().filter(|c| *c == call).count();
    assert_eq!(count("output-volume set 0.8 7"), 2, "{tries:?}");
    assert_eq!(count("media-control resume"), 2, "{tries:?}");
    // The next dictation must not take the low volume for the volume of the person.
    fs::remove_file(folder.0.path().join("broken")).unwrap();
    helpers.hold_sound(HeldSound::Pause).await;
    assert_eq!(folder.calls().len(), tries.len(), "it still knows both");
    helpers.release_sound().await;
    let calls = folder.calls();
    let last = &calls[tries.len()..];
    assert_eq!(last, ["output-volume set 0.8 7", "media-control resume"]);
    assert_eq!(
        fs::read_to_string(folder.0.path().join("volume")).unwrap(),
        "0.8"
    );
}

/// The helper works again before the second try.
#[tokio::test(flavor = "multi_thread")]
async fn a_give_back_tries_again_by_itself() {
    let folder = Folder::new();
    let helpers = folder.helpers();
    helpers.hold_sound(HeldSound::Duck).await;
    folder.put("broken", "busy");
    let release = {
        let helpers = helpers.clone();
        tokio::spawn(async move { helpers.release_sound().await })
    };
    tokio::time::sleep(Duration::from_millis(120)).await;
    fs::remove_file(folder.0.path().join("broken")).unwrap();
    release.await.unwrap();
    assert_eq!(
        fs::read_to_string(folder.0.path().join("volume")).unwrap(),
        "0.8"
    );
}
