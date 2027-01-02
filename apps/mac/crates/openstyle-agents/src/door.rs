//! The door of the app for the program `openstyle-mcp`: a Unix socket in the data folder, for the same user of this
//! Mac only. There is no port and no key. One connection is one question: the program writes it and closes its side,
//! the app writes the answer and closes the connection.
use crate::NOT_RUNNING;
use rustix::{fs, process::geteuid};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    io::{Error, ErrorKind, Result},
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    runtime::Handle,
    sync::Semaphore,
    task::JoinHandle,
    time::timeout,
};

const NAME: &str = "agents.sock";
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

/// The real folder and the socket in it. Both sides find the same one.
fn place(folder: &Path) -> Result<PathBuf> {
    let path = folder.canonicalize()?.join(NAME);
    if path.as_os_str().len() > LONGEST {
        let text = format!(
            "The path of the data folder is too long for a socket: {}",
            path.display()
        );
        return Err(Error::new(ErrorKind::InvalidInput, text));
    }
    Ok(path)
}

/// What is at the path. Anything but a socket of this user is an error, also a link to one.
fn look(path: &Path) -> Result<Option<(u64, u64)>> {
    let found = match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        found => found?,
    };
    if !found.file_type().is_socket() || found.uid() != geteuid().as_raw() {
        let text = format!("{} is not a socket of this user", path.display());
        return Err(Error::new(ErrorKind::PermissionDenied, text));
    }
    Ok(Some((found.dev(), found.ino())))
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

async fn write(stream: &mut UnixStream, what: &impl Serialize) -> Result<()> {
    stream.write_all(&serde_json::to_vec(what)?).await?;
    stream.shutdown().await
}

/// The open door. It closes when this goes away.
pub struct Door {
    path: PathBuf,
    /// The file that this door made. A later one at the same path is not ours to delete.
    own: (u64, u64),
    work: JoinHandle<()>,
}

impl Drop for Door {
    fn drop(&mut self) {
        self.work.abort();
        if look(&self.path).ok().flatten() == Some(self.own) {
            let _ = std::fs::remove_file(&self.path);
        }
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
    let path = place(folder)?;
    if look(&path)?.is_some() {
        // A socket that stays after a crash refuses each connection.
        match std::os::unix::net::UnixStream::connect(&path) {
            Ok(_) => return Err(ErrorKind::AddrInUse.into()),
            Err(e) if e.kind() == ErrorKind::ConnectionRefused => std::fs::remove_file(&path)?,
            Err(e) => return Err(e),
        }
    }
    let _on = on.enter();
    let listener = UnixListener::bind(&path)?;
    let own = look(&path)?.ok_or(ErrorKind::NotFound)?;
    let (answer, room) = (Arc::new(answer), Arc::new(Semaphore::new(AT_ONCE)));
    let work = on.spawn(async move {
        loop {
            let Ok(place) = room.clone().acquire_owned().await else {
                return;
            };
            let Ok((stream, _)) = listener.accept().await else {
                // No more files for a moment. The next try must not take a whole core.
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let answer = answer.clone();
            tokio::spawn(async move {
                let _place = place;
                let _ = serve(stream, &*answer).await;
            });
        }
    });
    let door = Door { path, own, work };
    fs::chmod(&door.path, fs::Mode::RUSR | fs::Mode::WUSR)?;
    Ok(door)
}

async fn serve<F: Future<Output = Answer>>(
    mut stream: UnixStream,
    answer: &impl Fn(Question) -> F,
) -> Result<()> {
    same_user(&stream)?;
    let question = timeout(TO_ASK, read(&mut stream)).await??;
    write(&mut stream, &answer(question).await).await
}

/// Asks the app of this folder. Each failure is an `Off` with a sentence for the agent.
pub async fn ask(folder: &Path, question: &Question) -> Answer {
    let asked = async {
        let path = place(folder)?;
        look(&path)?.ok_or(ErrorKind::NotFound)?;
        let mut stream = UnixStream::connect(&path).await?;
        same_user(&stream)?;
        write(&mut stream, question).await?;
        read(&mut stream).await
    };
    match timeout(TO_ANSWER, asked).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(e)) => {
            let silent = [ErrorKind::NotFound, ErrorKind::ConnectionRefused];
            if !silent.contains(&e.kind()) {
                eprintln!("openstyle-mcp: {e}");
            }
            Answer::Off(NOT_RUNNING.into())
        }
        Err(_) => Answer::Wrong("Openstyle did not answer in 2 minutes. Look if the change is there before you try again.".into()),
    }
}
