use openstyle_agents::{
    NOT_RUNNING,
    door::{Answer, Door, Question, ask, open},
};
use std::{
    io::{ErrorKind, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt, symlink},
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{runtime::Handle, sync::Notify};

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
    let socket = folder.path().join("agents/app.sock");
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
    let socket = folder.path().join("agents/app.sock");
    std::fs::create_dir(folder.path().join("agents")).unwrap();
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
    let socket = folder.path().join("agents/app.sock");
    std::fs::create_dir(folder.path().join("agents")).unwrap();
    std::fs::write(&socket, "a file").unwrap();
    assert!(echo(folder.path()).is_err());
    assert_eq!(std::fs::read_to_string(&socket).unwrap(), "a file");
    std::fs::remove_file(&socket).unwrap();

    // A link to a real door in another folder.
    let other = tempfile::tempdir().unwrap();
    let _door = echo(other.path()).unwrap();
    symlink(other.path().join("agents/app.sock"), &socket).unwrap();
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
    let socket = folder.path().join("agents/app.sock");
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

/// Counts its steps, and says when it began.
struct Slow(Arc<AtomicUsize>, Arc<Notify>);

impl Slow {
    fn open(folder: &Path) -> (Door, Self) {
        let own = Self(Arc::default(), Arc::default());
        let (steps, began) = (own.0.clone(), own.1.clone());
        let door = open(&Handle::current(), folder, move |_| {
            let (steps, began) = (steps.clone(), began.clone());
            async move {
                began.notify_one();
                loop {
                    // A step that nobody can interrupt. The end must wait for it.
                    std::thread::sleep(Duration::from_millis(10));
                    steps.fetch_add(1, SeqCst);
                    tokio::task::yield_now().await;
                    if steps.load(SeqCst) > 300 {
                        return Answer::Done("late".into());
                    }
                }
            }
        });
        (door.unwrap(), own)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_goes_on_after_the_door_closes() {
    for cut in [false, true] {
        let folder = tempfile::tempdir().unwrap();
        let (door, slow) = Slow::open(folder.path());
        let mut door = Some(door);
        let path = folder.path().to_owned();
        let asked = tokio::spawn(async move { ask(&path, &question(Some("x"))).await });
        slow.1.notified().await;
        // A connection that did not ask yet.
        let mut early = UnixStream::connect(folder.path().join("agents/app.sock")).unwrap();
        if cut {
            door.as_ref().unwrap().cut("Off now.");
        } else {
            door = None;
        }
        // Not one step more, also not in the same moment.
        let steps = slow.0.load(SeqCst);
        let answer = tokio::time::timeout(Duration::from_secs(5), asked).await;
        let answer = answer.expect("the agent waits").unwrap();
        let why = if cut { "Off now." } else { NOT_RUNNING };
        assert_eq!(answer, Answer::Off(why.into()));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(slow.0.load(SeqCst), steps);
        if !cut {
            // It began before the end, and it gets no work after it.
            let _ = early.write_all(&serde_json::to_vec(&question(Some("x"))).unwrap());
            let _ = early.shutdown(std::net::Shutdown::Write);
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(slow.0.load(SeqCst), steps);
        }
        drop(door);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_is_too_long_is_an_error_with_words() {
    let folder = tempfile::tempdir().unwrap();
    let _door = open(&Handle::current(), folder.path(), async |q: Question| {
        let size = q.tool.unwrap().parse().unwrap();
        Answer::Done("a".repeat(size))
    })
    .unwrap();
    // `{"Done":"…"}` has 11 more.
    let most = (32 << 20) - 11;
    let good = ask(folder.path(), &question(Some(&most.to_string()))).await;
    assert!(matches!(good, Answer::Done(text) if text.len() == most));
    let bad = ask(folder.path(), &question(Some(&(most + 1).to_string()))).await;
    assert!(
        matches!(&bad, Answer::Wrong(why) if why.contains("longer than 32 MB")),
        "another answer"
    );
    let long = ask(folder.path(), &question(Some(&"1".repeat(33 << 20)))).await;
    assert!(
        matches!(&long, Answer::Wrong(why) if why.contains("input")),
        "another answer"
    );
}

#[tokio::test]
async fn only_this_user_can_open_the_folder_of_the_socket() {
    let data = tempfile::tempdir().unwrap();
    let folder = data.path().join("agents");
    let mode = |path: &Path| path.symlink_metadata().unwrap().mode() & 0o777;
    drop(echo(data.path()).unwrap());
    assert_eq!(mode(&folder), 0o700);
    // An older folder that others can open.
    std::fs::set_permissions(&folder, PermissionsExt::from_mode(0o755)).unwrap();
    assert_eq!(ask(data.path(), &question(None)).await, off());
    let door = echo(data.path()).unwrap();
    assert_eq!(
        [mode(&folder), mode(&folder.join("app.sock"))],
        [0o700, 0o600]
    );
    assert!(matches!(
        ask(data.path(), &question(None)).await,
        Answer::Done(_)
    ));
    // Then the program does not trust it, also with a door in it.
    std::fs::set_permissions(&folder, PermissionsExt::from_mode(0o770)).unwrap();
    assert_eq!(ask(data.path(), &question(None)).await, off());
    drop(door);
    std::fs::remove_dir(&folder).unwrap();

    // A link to a good folder, and a file.
    let other = tempfile::tempdir().unwrap();
    let _door = echo(other.path()).unwrap();
    symlink(other.path().join("agents"), &folder).unwrap();
    assert!(echo(data.path()).is_err());
    assert_eq!(ask(data.path(), &question(None)).await, off());
    assert!(other.path().join("agents/app.sock").exists());
    std::fs::remove_file(&folder).unwrap();
    std::fs::write(&folder, "a file").unwrap();
    assert!(echo(data.path()).is_err());
    assert_eq!(std::fs::read_to_string(&folder).unwrap(), "a file");
}

#[tokio::test]
async fn the_door_removes_only_its_own_socket() {
    let data = tempfile::tempdir().unwrap();
    let (folder, away) = (data.path().join("agents"), data.path().join("away"));
    let door = echo(data.path()).unwrap();
    // Somebody moved the folder and put another one there.
    std::fs::rename(&folder, &away).unwrap();
    std::fs::create_dir(&folder).unwrap();
    let _other = UnixListener::bind(folder.join("app.sock")).unwrap();
    drop(door);
    assert!(folder.join("app.sock").exists());
    assert!(!away.join("app.sock").exists());
    // And a file in the place of the socket.
    std::fs::remove_dir_all(&folder).unwrap();
    let door = echo(data.path()).unwrap();
    std::fs::remove_file(folder.join("app.sock")).unwrap();
    std::fs::write(folder.join("app.sock"), "a file").unwrap();
    drop(door);
    assert!(folder.join("app.sock").is_file());
}
