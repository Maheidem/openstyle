use openstyle_agents::{
    NOT_RUNNING,
    door::{Answer, Door, Question, ask, open},
};
use std::{
    io::{ErrorKind, Write},
    os::unix::{
        fs::{MetadataExt, symlink},
        net::{UnixListener, UnixStream},
    },
    path::Path,
};
use tokio::runtime::Handle;

fn question(tool: Option<&str>) -> Question {
    Question {
        agent: "test/1".into(),
        tool: tool.map(Into::into),
        args: serde_json::json!({ "é": [1, null] }),
    }
}

/// Gives each question back.
fn echo(folder: &Path) -> std::io::Result<Door> {
    open(&Handle::current(), folder, async |q: Question| {
        Answer::Done(serde_json::to_string(&q).unwrap())
    })
}

fn off() -> Answer {
    Answer::Off(NOT_RUNNING.into())
}

#[tokio::test]
async fn the_answer_comes_back_and_the_file_goes_with_the_door() {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("agents.sock");
    assert_eq!(ask(folder.path(), &question(None)).await, off());
    let door = echo(folder.path()).unwrap();
    assert_eq!(socket.symlink_metadata().unwrap().mode() & 0o777, 0o600);
    let q = question(Some("list_tags"));
    let mut all = tokio::task::JoinSet::new();
    for _ in 0..50 {
        let (folder, q) = (folder.path().to_owned(), q.clone());
        all.spawn(async move { ask(&folder, &q).await });
    }
    for answer in all.join_all().await {
        assert_eq!(answer, Answer::Done(serde_json::to_string(&q).unwrap()));
    }
    drop(door);
    assert!(!socket.exists());
    assert_eq!(ask(folder.path(), &q).await, off());
}

#[tokio::test]
async fn a_socket_of_a_crash_goes_and_one_in_use_stays() {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("agents.sock");
    drop(UnixListener::bind(&socket).unwrap());
    assert!(socket.exists());
    let door = echo(folder.path()).unwrap();
    let second = echo(folder.path()).err().unwrap();
    assert_eq!(second.kind(), ErrorKind::AddrInUse);
    assert!(matches!(
        ask(folder.path(), &question(None)).await,
        Answer::Done(_)
    ));
    // Another program put its own socket there. It is not ours to delete.
    std::fs::remove_file(&socket).unwrap();
    let _other = UnixListener::bind(&socket).unwrap();
    drop(door);
    assert!(socket.exists());
}

#[tokio::test]
async fn nothing_but_a_socket_is_used_or_deleted() {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("agents.sock");
    std::fs::write(&socket, "a file").unwrap();
    assert!(echo(folder.path()).is_err());
    assert_eq!(std::fs::read_to_string(&socket).unwrap(), "a file");
    std::fs::remove_file(&socket).unwrap();

    // A link to a real door in another folder.
    let other = tempfile::tempdir().unwrap();
    let _door = echo(other.path()).unwrap();
    symlink(other.path().join("agents.sock"), &socket).unwrap();
    assert!(echo(folder.path()).is_err());
    assert!(socket.is_symlink());
    assert_eq!(ask(folder.path(), &question(None)).await, off());
}

#[tokio::test]
async fn a_path_that_is_too_long_is_an_error_with_words() {
    let folder = tempfile::tempdir().unwrap();
    let long = folder.path().join("a".repeat(90));
    std::fs::create_dir(&long).unwrap();
    let error = echo(&long).err().unwrap();
    assert!(error.to_string().contains("too long for a socket"));
    assert_eq!(ask(&long, &question(None)).await, off());
}

#[tokio::test]
async fn bad_words_and_silence_do_not_close_the_door() {
    let folder = tempfile::tempdir().unwrap();
    let _door = echo(folder.path()).unwrap();
    let socket = folder.path().join("agents.sock");
    let mut bad = UnixStream::connect(&socket).unwrap();
    bad.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    drop(bad);
    let _silent: Vec<_> = (0..8)
        .map(|_| UnixStream::connect(&socket).unwrap())
        .collect();
    assert!(matches!(
        ask(folder.path(), &question(None)).await,
        Answer::Done(_)
    ));
}
