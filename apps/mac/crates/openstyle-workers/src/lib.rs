//! Starts a helper process, waits until it is ready, starts it again after a crash, and stops it
//! with everything that it started. The rules are those of the Electron app: `key-listener.ts`,
//! `meeting-capture-helper.ts`, `mlx-asr/http-worker.ts` and `whisper/server.ts`.

mod frames;

pub use frames::{Channel, Frames, OutOfStep};
use rustix::process::{Pid, Signal, kill_process_group};
use std::{ffi::OsString, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{Instant, sleep, timeout},
};

/// How a helper says that it is ready.
#[derive(Clone, Debug)]
pub enum Ready {
    /// A line of JSON on the standard output: `{"type":"ready",…}`. The MLX worker.
    /// `{"type":"error","error":"…"}` is a failed start.
    Json,
    /// `{"type":"started"}` on the standard output. The Core ML worker.
    Started,
    /// The line `READY` on the standard output. The key listener.
    Output,
    /// The line `READY` on the standard error. The meeting capture: its output is audio frames.
    Error,
    /// A port of this Mac takes connections. The whisper server.
    Port(u16),
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    pub ready: Ready,
    /// The standard output holds audio frames and not lines.
    pub frames: bool,
    pub start_timeout: Duration,
    /// From the polite stop (closed input and SIGTERM) to SIGKILL.
    pub stop_timeout: Duration,
    /// Starts after a crash, one after the other. 0: the caller starts it again.
    pub restarts: u32,
    /// The wait before start number n is n times this.
    pub restart_delay: Duration,
    /// After this time without a crash, the count of the restarts begins again.
    pub healthy_after: Duration,
}

impl Spec {
    pub fn new(program: impl Into<PathBuf>, ready: Ready) -> Self {
        Self {
            program: program.into(),
            args: vec![],
            env: vec![],
            frames: matches!(ready, Ready::Error),
            ready,
            start_timeout: Duration::from_secs(180),
            stop_timeout: Duration::from_secs(5),
            restarts: 5,
            restart_delay: Duration::from_secs(2),
            healthy_after: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Event {
    /// Also after each restart. With `Ready::Json`, the line of the helper.
    Ready {
        pid: u32,
        line: Option<serde_json::Value>,
    },
    Output(String),
    Error(String),
    Frame(Channel, Vec<u8>),
    /// The helper stopped and nobody asked for it. `restart_in` is `None` when it stays stopped.
    Exited {
        code: Option<i32>,
        restart_in: Option<Duration>,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("the helper did not start: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("the helper was not ready after {0:?}")]
    Timeout(Duration),
    /// The end of its standard error names the cause.
    #[error("the helper stopped before it was ready (code {code:?}): {last}")]
    Exited { code: Option<i32>, last: String },
    #[error("the helper reported: {0}")]
    Reported(String),
}

/// Runs a helper that answers and ends, for example `macos-output-volume get`. After `limit` it is killed.
pub async fn run(
    program: impl AsRef<std::ffi::OsStr>,
    args: &[&str],
    limit: Duration,
) -> Result<std::process::Output, StartError> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    Ok(timeout(limit, output)
        .await
        .map_err(|_| StartError::Timeout(limit))??)
}

/// A running helper. When this value goes away, the helper stops.
pub struct Worker {
    commands: mpsc::UnboundedSender<Request>,
    supervisor: JoinHandle<()>,
}

enum Request {
    Write(String),
    Stop(oneshot::Sender<()>),
}

impl Worker {
    /// Returns when the helper is ready. A failed first start is an error and has no restart.
    /// The events have no limit in number, so that a slow reader never loses audio.
    pub async fn start(spec: Spec) -> Result<(Self, mpsc::UnboundedReceiver<Event>), StartError> {
        let (events, receiver) = mpsc::unbounded_channel();
        let (commands, inbox) = mpsc::unbounded_channel();
        let process = Process::start(&spec, &events).await?;
        let supervisor = tokio::spawn(supervise(spec, process, events, inbox));
        Ok((
            Self {
                commands,
                supervisor,
            },
            receiver,
        ))
    }

    /// Writes one line to the standard input. Between a crash and the restart it is lost.
    pub fn write(&self, line: impl Into<String>) {
        let _ = self.commands.send(Request::Write(line.into()));
    }

    /// Returns when the process is gone and collected, so no zombie stays.
    pub async fn stop(self) {
        let (done, wait) = oneshot::channel();
        if self.commands.send(Request::Stop(done)).is_ok() {
            let _ = wait.await;
        }
        let _ = self.supervisor.await;
    }
}

async fn supervise(
    spec: Spec,
    mut process: Process,
    events: mpsc::UnboundedSender<Event>,
    mut inbox: mpsc::UnboundedReceiver<Request>,
) {
    let mut crashes = 0;
    loop {
        let since = Instant::now();
        let mut code = loop {
            tokio::select! {
                status = process.child.wait() => {
                    process.end_group(Signal::KILL); // what the helper started and left behind
                    process.drain().await;
                    break status.ok().and_then(|s| s.code());
                }
                command = inbox.recv() => match command {
                    Some(Request::Write(line)) => process.write(line),
                    Some(Request::Stop(done)) => {
                        process.stop(spec.stop_timeout).await;
                        let _ = done.send(());
                        return;
                    }
                    None => return process.stop(spec.stop_timeout).await,
                },
            }
        };
        if since.elapsed() >= spec.healthy_after {
            crashes = 0;
        }
        process = loop {
            crashes += 1;
            // Code 0 is a helper that is done.
            let again = code != Some(0) && crashes <= spec.restarts;
            let restart_in = again.then(|| spec.restart_delay * crashes);
            let _ = events.send(Event::Exited { code, restart_in });
            let Some(delay) = restart_in else { return };
            // A stop also ends the wait and the start.
            let next = async {
                sleep(delay).await;
                Process::start(&spec, &events).await
            };
            let stopped = async {
                loop {
                    match inbox.recv().await {
                        Some(Request::Write(_)) => {}
                        Some(Request::Stop(done)) => return Some(done),
                        None => return None,
                    }
                }
            };
            tokio::select! {
                started = next => match started {
                    Ok(process) => break process,
                    Err(StartError::Exited { code: c, .. }) => code = c,
                    Err(_) => code = None,
                },
                done = stopped => {
                    if let Some(done) = done { let _ = done.send(()); }
                    return;
                }
            }
        };
    }
}

struct Process {
    child: Child,
    /// The helper leads its own group. PyInstaller starts a second process, which must also stop.
    group: Pid,
    input: mpsc::UnboundedSender<String>,
    writer: JoinHandle<()>,
    readers: Vec<JoinHandle<()>>,
}

/// What a reader saw before the helper was ready.
enum Sign {
    Ready(Option<serde_json::Value>),
    Failed(String),
    Last(String),
}

impl Process {
    async fn start(spec: &Spec, events: &mpsc::UnboundedSender<Event>) -> Result<Self, StartError> {
        let mut child = Command::new(&spec.program)
            .args(&spec.args)
            .envs(spec.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()?;
        let pid = child.id().expect("a new process has an id");
        let (signs, mut seen) = mpsc::unbounded_channel();
        let output = child.stdout.take().expect("piped");
        let error = child.stderr.take().expect("piped");
        let stdin = child.stdin.take().expect("piped");
        let (input, lines) = mpsc::unbounded_channel();
        let readers = vec![
            if spec.frames {
                tokio::spawn(read_frames(output, events.clone()))
            } else {
                tokio::spawn(read_lines(
                    output,
                    spec.ready.clone(),
                    true,
                    events.clone(),
                    signs.clone(),
                ))
            },
            tokio::spawn(read_lines(
                error,
                spec.ready.clone(),
                false,
                events.clone(),
                signs,
            )),
        ];
        // From here on, a drop of `process` also ends the group.
        let mut process = Self {
            group: Pid::from_raw(pid as i32).expect("not 0"),
            input,
            writer: tokio::spawn(write_lines(stdin, lines)),
            child,
            readers,
        };

        let mut last = String::new();
        let wait = async {
            let mut open = true;
            loop {
                tokio::select! {
                    biased;
                    sign = seen.recv(), if open => match sign {
                        Some(Sign::Ready(line)) => return Ok(line),
                        Some(Sign::Failed(text)) => return Err(StartError::Reported(text)),
                        Some(Sign::Last(text)) => keep_end(&mut last, &text),
                        None => open = false,
                    },
                    () = connects(&spec.ready) => return Ok(None),
                    status = process.child.wait() => {
                        process.drain().await;
                        while let Ok(sign) = seen.try_recv() {
                            match sign {
                                Sign::Failed(text) => return Err(StartError::Reported(text)),
                                Sign::Last(text) => keep_end(&mut last, &text),
                                Sign::Ready(_) => {}
                            }
                        }
                        return Err(StartError::Exited { code: status.ok().and_then(|s| s.code()), last });
                    }
                }
            }
        };
        let result = timeout(spec.start_timeout, wait)
            .await
            .unwrap_or(Err(StartError::Timeout(spec.start_timeout)));
        match result {
            Ok(line) => {
                let _ = events.send(Event::Ready { pid, line });
                Ok(process)
            }
            Err(error) => {
                process.end_group(Signal::KILL);
                let _ = process.child.wait().await;
                Err(error)
            }
        }
    }

    fn write(&self, line: String) {
        let _ = self.input.send(line);
    }

    /// Closed input, SIGTERM, and SIGKILL after `grace`.
    async fn stop(mut self, grace: Duration) {
        self.writer.abort(); // closes the input, also when the helper does not read it
        self.end_group(Signal::TERM);
        let _ = timeout(grace, self.child.wait()).await;
        self.end_group(Signal::KILL);
        let _ = self.child.wait().await;
        self.drain().await;
    }

    fn end_group(&self, signal: Signal) {
        // An error means that no process of the group is left.
        let _ = kill_process_group(self.group, signal);
    }

    /// Reads what is still in the pipes. A process outside the group could hold a pipe open.
    async fn drain(&mut self) {
        for mut reader in self.readers.drain(..) {
            if timeout(Duration::from_secs(1), &mut reader).await.is_err() {
                reader.abort();
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // Only while the leader is not collected: later the number can belong to another process.
        if self.child.id().is_some() {
            self.end_group(Signal::KILL);
        }
    }
}

/// A task of its own: a helper that does not read must not block the supervisor.
async fn write_lines(mut to: ChildStdin, mut lines: mpsc::UnboundedReceiver<String>) {
    while let Some(line) = lines.recv().await {
        if to.write_all(format!("{line}\n").as_bytes()).await.is_err() {
            return; // the helper is gone, and its exit tells the rest
        }
    }
}

/// A Python program writes the cause some lines before its last one.
fn keep_end(end: &mut String, line: &str) {
    if !end.is_empty() {
        end.push('\n');
    }
    end.push_str(line);
    let extra = end.chars().count().saturating_sub(600);
    if let Some((at, _)) = end.char_indices().nth(extra) {
        end.drain(..at);
    }
}

/// Waits until the port takes a connection. For the other kinds it never returns.
async fn connects(ready: &Ready) {
    let Ready::Port(port) = ready else {
        return std::future::pending().await;
    };
    while tokio::net::TcpStream::connect(("127.0.0.1", *port))
        .await
        .is_err()
    {
        sleep(Duration::from_millis(50)).await;
    }
}

async fn read_lines(
    from: impl AsyncRead + Unpin,
    ready: Ready,
    output: bool,
    events: mpsc::UnboundedSender<Event>,
    signs: mpsc::UnboundedSender<Sign>,
) {
    let mut from = BufReader::new(from);
    let mut bytes = vec![];
    while matches!(from.read_until(b'\n', &mut bytes).await, Ok(n) if n > 0) {
        let line = String::from_utf8_lossy(&bytes).trim().to_owned();
        bytes.clear();
        if line.is_empty() {
            continue;
        }
        let sign = match (&ready, output) {
            (Ready::Started, true) => serde_json::from_str::<serde_json::Value>(&line)
                .ok()
                .filter(|value| value["type"] == "started")
                .map(|value| Sign::Ready(Some(value))),
            (Ready::Json, true) => serde_json::from_str::<serde_json::Value>(&line)
                .ok()
                .and_then(|value| match value["type"].as_str() {
                    Some("ready") => Some(Sign::Ready(Some(value))),
                    Some("error") => Some(Sign::Failed(
                        value["error"].as_str().unwrap_or(&line).to_owned(),
                    )),
                    _ => None,
                }),
            (Ready::Output, true) | (Ready::Error, false) if line == "READY" => {
                Some(Sign::Ready(None))
            }
            _ => None,
        };
        // After the start nobody listens to the signs. The events go on.
        if let Some(sign) = sign {
            let _ = signs.send(sign);
        } else if !output {
            let _ = signs.send(Sign::Last(line.clone()));
        }
        let _ = events.send(if output {
            Event::Output(line)
        } else {
            Event::Error(line)
        });
    }
}

async fn read_frames(mut from: impl AsyncRead + Unpin, events: mpsc::UnboundedSender<Event>) {
    let mut frames = Frames::default();
    let mut bytes = vec![0; 64 * 1024];
    while let Ok(n @ 1..) = from.read(&mut bytes).await {
        let result = frames.push(&bytes[..n], |channel, audio| {
            let _ = events.send(Event::Frame(channel, audio));
        });
        if let Err(error) = result {
            // The closed pipe stops the helper: its next write fails.
            let _ = events.send(Event::Error(error.to_string()));
            return;
        }
    }
}
