//! The door of the app for the program `openstyle-mcp`: a Unix socket in the data folder, for the same user of this
//! Mac only. There is no port and no key. One connection is one question: the program writes it and closes its side,
//! the app writes the answer and closes the connection.
use crate::NOT_RUNNING;
use rustix::{fs, process::geteuid};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    future::poll_fn,
    io::{Error, ErrorKind, Result},
    os::{fd::OwnedFd, unix::fs::DirBuilderExt},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, Weak},
    task::{Context, Poll, Waker},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    runtime::Handle,
    sync::Semaphore,
    task::{JoinHandle, JoinSet},
    time::timeout,
};

/// In the data folder, and only for this user.
const FOLDER: &str = "agents";
const NAME: &str = "app.sock";
/// The device and the number of a file.
type Own = (u64, u64);
const TOO_LONG: &str =
    "The answer is longer than 32 MB. Ask for a smaller part, for example with limit and offset.";
/// macOS keeps 104 bytes for the path, with the zero at its end.
const LONGEST: usize = 103;
/// More than each tool takes: 5,000 parts of a transcript with real text are about 2 MB.
const MOST: u64 = 32 << 20;
/// How many questions the app works on at one time. The others wait.
const AT_ONCE: usize = 16;
/// The program writes its question at once. A connection that says nothing does not stay open.
const TO_ASK: Duration = Duration::from_secs(10);
/// As the program of the Electron app. A search can load its model first.
const TO_ANSWER: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    /// `<name>/<version>` of the agent, for the log and for the rows that it writes.
    pub agent: String,
    /// `None` asks only if the tools are there.
    pub tool: Option<String>,
    #[serde(default)]
    pub args: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Answer {
    /// JSON text.
    Done(String),
    /// A sentence for the agent.
    Wrong(String),
    /// The tools are not there now, and why.
    Off(String),
}

/// The folder of the socket, and the socket in it. Both sides find the same one.
fn place(data: &Path) -> Result<(PathBuf, PathBuf)> {
    let folder = data.canonicalize()?.join(FOLDER);
    let path = folder.join(NAME);
    if path.as_os_str().len() > LONGEST {
        let text = format!(
            "The path of the data folder is too long for a socket: {}",
            path.display()
        );
        return Err(Error::new(ErrorKind::InvalidInput, text));
    }
    Ok((folder, path))
}

fn refused(path: &Path, why: &str) -> Error {
    let text = format!("{} {why}", path.display());
    Error::new(ErrorKind::PermissionDenied, text)
}

/// The folder that only this user can open. What happens in it goes through this handle, so nobody can put another
/// folder in its place.
struct Room {
    folder: OwnedFd,
    path: PathBuf,
}

impl Room {
    /// `make`: the app makes it and corrects its rights. The program only looks.
    fn open(path: PathBuf, make: bool) -> Result<Self> {
        if make {
            match std::fs::DirBuilder::new().mode(0o700).create(&path) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
        }
        // A link is an error here.
        let flags = fs::OFlags::DIRECTORY | fs::OFlags::NOFOLLOW | fs::OFlags::CLOEXEC;
        let folder = fs::open(&path, flags, fs::Mode::empty())?;
        let found = fs::fstat(&folder)?;
        if found.st_uid != geteuid().as_raw() {
            return Err(refused(&path, "is not a folder of this user"));
        }
        if found.st_mode & 0o077 != 0 {
            if !make {
                return Err(refused(&path, "is open to others"));
            }
            fs::fchmod(&folder, fs::Mode::RWXU)?;
        }
        Ok(Self { folder, path })
    }

    /// The socket in it. Anything but a socket of this user is an error, also a link to one.
    fn look(&self) -> Result<Option<Own>> {
        let found = match fs::statat(&self.folder, NAME, fs::AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            found => found?,
        };
        let socket = fs::FileType::from_raw_mode(found.st_mode) == fs::FileType::Socket;
        if !socket || found.st_uid != geteuid().as_raw() {
            let path = self.path.join(NAME);
            return Err(refused(&path, "is not a socket of this user"));
        }
        Ok(Some((found.st_dev as u64, found.st_ino)))
    }

    /// Takes this one socket away, and no later one at the same place.
    fn remove(&self, own: Own) -> Result<()> {
        match self.look()? == Some(own) {
            true => Ok(fs::unlinkat(&self.folder, NAME, fs::AtFlags::empty())?),
            false => Ok(()),
        }
    }
}

fn same_user(stream: &UnixStream) -> Result<()> {
    if stream.peer_cred()?.uid() == geteuid().as_raw() {
        return Ok(());
    }
    let text = "the other side is not this user";
    Err(Error::new(ErrorKind::PermissionDenied, text))
}

async fn read<T: DeserializeOwned>(stream: &mut UnixStream) -> Result<T> {
    let mut bytes = vec![];
    stream.take(MOST + 1).read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > MOST {
        return Err(Error::new(ErrorKind::InvalidData, "more than 32 MB"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}

/// JSON of 32 MB at the most. `None`: it is longer. Then it takes no more memory than that.
fn packed(what: &impl Serialize) -> Result<Option<Vec<u8>>> {
    struct Most(Vec<u8>, bool);
    impl std::io::Write for Most {
        fn write(&mut self, part: &[u8]) -> Result<usize> {
            if (self.0.len() + part.len()) as u64 > MOST {
                self.1 = true;
                return Err(ErrorKind::FileTooLarge.into());
            }
            self.0.extend_from_slice(part);
            Ok(part.len())
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }
    let mut out = Most(vec![], false);
    match serde_json::to_writer(&mut out, what) {
        Ok(()) => Ok(Some(out.0)),
        Err(_) if out.1 => Ok(None),
        Err(e) => Err(e.into()),
    }
}

async fn write(stream: &mut UnixStream, bytes: &[u8]) -> Result<()> {
    stream.write_all(bytes).await?;
    stream.shutdown().await
}

type Work = Pin<Box<dyn Future<Output = Answer> + Send>>;

/// The work on one question. The app can end it from outside at each moment.
#[derive(Default)]
struct Call(Mutex<CallState>);

#[derive(Default)]
struct CallState {
    /// Gone after its end.
    work: Option<Work>,
    wake: Option<Waker>,
    /// The app ended it, and this is what the agent hears.
    cut: Option<Answer>,
}

impl Call {
    fn state(&self) -> MutexGuard<'_, CallState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits for a step that runs now, and after that no step of this work runs.
    fn end(&self, why: &Answer) {
        let (work, wake) = {
            let mut state = self.state();
            state.cut = Some(why.clone());
            (state.work.take(), state.wake.take())
        };
        drop(work);
        if let Some(wake) = wake {
            wake.wake();
        }
    }

    fn step(&self, context: &mut Context) -> Poll<Answer> {
        let mut state = self.state();
        if let Some(why) = state.cut.clone() {
            return Poll::Ready(why);
        }
        let Some(work) = &mut state.work else {
            return Poll::Ready(Answer::Off(NOT_RUNNING.into()));
        };
        let step = work.as_mut().poll(context);
        match step {
            Poll::Ready(_) => state.work = None,
            Poll::Pending => state.wake = Some(context.waker().clone()),
        }
        step
    }
}

/// The questions that the app works on now.
#[derive(Default)]
struct Calls(Mutex<CallsState>);

#[derive(Default)]
struct CallsState {
    closed: bool,
    all: Vec<Weak<Call>>,
}

impl Calls {
    fn state(&self) -> MutexGuard<'_, CallsState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn run(&self, work: impl FnOnce() -> Work) -> Answer {
        let call = {
            let mut state = self.state();
            if state.closed {
                return Answer::Off(NOT_RUNNING.into());
            }
            let call = Arc::new(Call::default());
            call.state().work = Some(work());
            state.all.retain(|c| c.strong_count() > 0);
            state.all.push(Arc::downgrade(&call));
            call
        };
        poll_fn(|context| call.step(context)).await
    }

    fn end(&self, why: &Answer, closes: bool) {
        let all = {
            let mut state = self.state();
            state.closed |= closes;
            std::mem::take(&mut state.all)
        };
        for call in all.iter().filter_map(Weak::upgrade) {
            call.end(why);
        }
    }
}

/// The open door. It closes when this goes away: no work on a question goes on after that.
pub struct Door {
    room: Room,
    /// The file that this door made. A later one at the same path is not ours to delete.
    own: Own,
    calls: Arc<Calls>,
    /// It holds the connections too.
    work: JoinHandle<()>,
}

impl Door {
    /// Ends the work on each question of this moment. The agents hear why, and the door stays open. Do not call it
    /// inside an answer.
    pub fn cut(&self, why: &str) {
        self.calls.end(&Answer::Off(why.into()), false);
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.calls.end(&Answer::Off(NOT_RUNNING.into()), true);
        self.work.abort();
        let _ = self.room.remove(self.own);
    }
}

/// Opens the door in this folder. `AddrInUse` says that another app with the same data has one.
pub fn open<F>(
    on: &Handle,
    folder: &Path,
    answer: impl Fn(Question) -> F + Send + Sync + 'static,
) -> Result<Door>
where
    F: Future<Output = Answer> + Send + 'static,
{
    let (folder, path) = place(folder)?;
    let room = Room::open(folder, true)?;
    if let Some(old) = room.look()? {
        // A socket that stays after a crash refuses each connection.
        match std::os::unix::net::UnixStream::connect(&path) {
            Ok(_) => return Err(ErrorKind::AddrInUse.into()),
            Err(e) if e.kind() == ErrorKind::ConnectionRefused => room.remove(old)?,
            Err(e) => return Err(e),
        }
    }
    let _on = on.enter();
    // Nobody else can open the folder, so nobody comes in before the rights of the file are right.
    let listener = UnixListener::bind(&path)?;
    let own = room.look()?.ok_or(ErrorKind::NotFound)?;
    let (answer, calls) = (Arc::new(answer), Arc::<Calls>::default());
    let (ours, places) = (calls.clone(), Arc::new(Semaphore::new(AT_ONCE)));
    let work = on.spawn(async move {
        // They end with this task.
        let mut all = JoinSet::new();
        loop {
            while all.try_join_next().is_some() {}
            let Ok(place) = places.clone().acquire_owned().await else {
                return;
            };
            let Ok((stream, _)) = listener.accept().await else {
                // No more files for a moment. The next try must not take a whole core.
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let (answer, calls) = (answer.clone(), ours.clone());
            all.spawn(async move {
                let _place = place;
                let _ = serve(stream, &*answer, &calls).await;
            });
        }
    });
    let door = Door {
        room,
        own,
        calls,
        work,
    };
    fs::chmodat(
        &door.room.folder,
        NAME,
        fs::Mode::RUSR | fs::Mode::WUSR,
        fs::AtFlags::empty(),
    )?;
    Ok(door)
}

async fn serve<F>(
    mut stream: UnixStream,
    answer: &impl Fn(Question) -> F,
    calls: &Calls,
) -> Result<()>
where
    F: Future<Output = Answer> + Send + 'static,
{
    same_user(&stream)?;
    let question = timeout(TO_ASK, read(&mut stream)).await??;
    let answer = calls.run(|| Box::pin(answer(question))).await;
    let bytes = match packed(&answer)? {
        Some(bytes) => bytes,
        None => serde_json::to_vec(&Answer::Wrong(TOO_LONG.into()))?,
    };
    write(&mut stream, &bytes).await
}

/// Asks the app of this folder. Each failure is an `Off` with a sentence for the agent.
pub async fn ask(folder: &Path, question: &Question) -> Answer {
    let asked = async {
        let Some(bytes) = packed(question)? else {
            return Ok(Answer::Wrong("The input is longer than 32 MB.".into()));
        };
        let (folder, path) = place(folder)?;
        let room = Room::open(folder, false)?;
        room.look()?.ok_or(ErrorKind::NotFound)?;
        let mut stream = UnixStream::connect(&path).await?;
        same_user(&stream)?;
        write(&mut stream, &bytes).await?;
        read(&mut stream).await
    };
    match timeout(TO_ANSWER, asked).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(e)) => {
            // The last one: the app ended in the middle of the answer.
            let silent = [
                ErrorKind::NotFound,
                ErrorKind::ConnectionRefused,
                ErrorKind::UnexpectedEof,
            ];
            if !silent.contains(&e.kind()) {
                eprintln!("openstyle-mcp: {e}");
            }
            Answer::Off(NOT_RUNNING.into())
        }
        Err(_) => Answer::Wrong("Openstyle did not answer in 2 minutes. Look if the change is there before you try again.".into()),
    }
}
