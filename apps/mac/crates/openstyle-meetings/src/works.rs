//! The work for meetings and its programs. The end of the app stops them, and waits for all of them.

use std::{
    io,
    process::{ExitStatus, Stdio},
    sync::Arc,
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    sync::{OwnedRwLockReadGuard, RwLock, oneshot, watch},
};

#[derive(Clone, Default)]
pub struct Works {
    stop: Arc<watch::Sender<bool>>,
    /// Each work reads it, and the end of the app writes it.
    running: Arc<RwLock<()>>,
}

/// `Works::ended` waits until this value is gone.
pub type Hold = OwnedRwLockReadGuard<()>;

impl Works {
    /// `None`: the app ends, and nothing new starts. A work that has its place before `stop` comes to
    /// its end before `ended` returns.
    pub fn hold(&self) -> Option<Hold> {
        let hold = self.running.clone().try_read_owned().ok()?;
        (!self.stopped()).then_some(hold)
    }

    /// The same end of the app, and a count of its own: `ended` waits only for what this value runs. Keep a
    /// `Hold` of the first one as long.
    pub fn apart(&self) -> Self {
        Self {
            stop: self.stop.clone(),
            running: Arc::default(),
        }
    }

    pub fn stopped(&self) -> bool {
        *self.stop.borrow()
    }

    /// Waits for `stop`.
    pub async fn stops(&self) {
        let _ = self.stop.subscribe().wait_for(|stop| *stop).await;
    }

    pub fn stop(&self) {
        self.stop.send_replace(true);
    }

    pub async fn ended(&self) {
        drop(self.running.write().await);
    }

    /// Runs a program to its end, and gives what it prints. It is killed when the app ends, and when
    /// the caller does not wait any more.
    pub async fn output(&self, command: &mut Command) -> io::Result<(ExitStatus, Vec<u8>)> {
        let ends = || io::Error::other("the app ends");
        let hold = self.hold().ok_or_else(ends)?;
        let quiet = command.stdin(Stdio::null()).stderr(Stdio::null());
        let mut child = quiet.stdout(Stdio::piped()).kill_on_drop(true).spawn()?;
        let (mut tell, told) = oneshot::channel();
        let works = self.clone();
        // Not in the future of the caller: only here somebody sees that a killed program is gone.
        tokio::spawn(async move {
            let _hold = hold;
            let (mut out, mut text) = (child.stdout.take().expect("piped"), vec![]);
            let end = async {
                out.read_to_end(&mut text).await?;
                child.wait().await
            };
            let end = tokio::select! {
                end = end => Some(end),
                () = tell.closed() => None,
                () = works.stops() => None,
            };
            match end {
                Some(end) => _ = tell.send(end.map(|status| (status, text))),
                None => _ = child.kill().await,
            }
        });
        told.await.map_err(|_| ends())?
    }
}
