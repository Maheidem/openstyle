#![allow(dead_code)] // each test file uses a part

use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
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
