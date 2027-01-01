#![allow(dead_code)] // each test file uses a part

use openstyle_providers::{
    http::Http,
    lanes::Lanes,
    local::{Local, Programs},
    pool::Pool,
};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};

pub const PROGRAM: &str = env!("CARGO_BIN_EXE_fake-providers");

/// A false cloud. It stops with the test.
pub struct Fake {
    child: Child,
    pub url: String,
}

impl Fake {
    pub fn start() -> Self {
        let mut child = Command::new(PROGRAM)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        Self {
            child,
            url: line.trim().into(),
        }
    }

    /// What goes wrong in the false Hugging Face from now on.
    pub fn hub(&self, mode: &str) {
        let url = format!("{}/hub/{mode}", self.url);
        let done = Command::new("/usr/bin/curl")
            .args(["-sf", "-X", "POST", &url])
            .status();
        assert!(done.unwrap().success());
    }

    /// The requests so far.
    pub fn seen(&self) -> Vec<Value> {
        let out = Command::new("/usr/bin/curl")
            .args(["-s", &format!("{}/seen", self.url)])
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        self.child.wait().unwrap();
    }
}

/// The false worker under an own name, so that `models` counts only those of this test. With
/// `cargo test`, all tests of a file run in one process.
pub fn worker() -> std::path::PathBuf {
    let path = tempfile::tempdir().unwrap().keep().join("worker");
    std::os::unix::fs::symlink(PROGRAM, &path).unwrap();
    path
}

/// The processes of the local models that run from this program.
pub fn pids(worker: &std::path::Path) -> Vec<String> {
    let me = std::process::id().to_string();
    let pattern = format!("{}.*model", worker.display());
    let out = Command::new("/usr/bin/pgrep")
        .args(["-P", &me, "-f", &pattern])
        .output();
    let text = String::from_utf8(out.unwrap().stdout).unwrap();
    text.lines().map(Into::into).collect()
}

pub fn models(worker: &std::path::Path) -> usize {
    pids(worker).len()
}

/// A Hugging Face folder with these models, as far as the app looks: one file for each.
pub fn hf_home(models: &[&str]) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    models.iter().for_each(|m| add_model(home.path(), m));
    home
}

pub fn add_model(home: &std::path::Path, model: &str) {
    let name = format!("hub/models--{}/snapshots/1", model.replace('/', "--"));
    let folder = home.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("model.safetensors"), "{}").unwrap();
}

pub const ASR: [&str; 5] = [
    "mlx-community/Qwen3-ASR-1.7B-8bit",
    "mlx-community/Qwen3-ASR-0.6B-8bit",
    "mlx-community/SenseVoiceSmall",
    "mlx-community/parakeet-tdt-0.6b-v3",
    "mlx-community/cohere-transcribe-2.0-nano-8bit",
];
pub const LLM: &str = "mlx-community/gemma-4-E2B-it-qat-4bit";

/// A cleanup alone, with its models.
pub fn cleanup(wait: Duration, programs: Programs) -> openstyle_providers::cleanup::Cleanup {
    let pool = Arc::new(Pool::new(programs, Local::default()));
    openstyle_providers::cleanup::Cleanup::new(Http::new(wait), pool, Arc::<Lanes>::default())
}

/// A folder with a database that is open here. Never with `fs::copy`: when this process closes a file, macOS takes
/// away all of its locks on that file, also those of SQLite. Then the next program cuts the shared file of the
/// database, and this process dies with SIGBUS.
pub fn copy(from: &std::path::Path, to: &std::path::Path) {
    let mut command = Command::new("/bin/cp");
    assert!(
        command
            .arg("-R")
            .args([from, to])
            .status()
            .unwrap()
            .success()
    );
}
