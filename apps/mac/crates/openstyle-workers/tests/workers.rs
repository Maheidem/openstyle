//! Spike 0.3: the life of a helper process, with a false helper.

use openstyle_workers::{Channel, Event, Ready, Spec, StartError, Worker};
use std::time::{Duration, Instant};
use tokio::{sync::mpsc::UnboundedReceiver, time::timeout};

fn spec(ready: Ready, args: &[&str]) -> Spec {
    Spec {
        args: args.iter().map(Into::into).collect(),
        start_timeout: Duration::from_secs(10),
        stop_timeout: Duration::from_millis(300),
        restart_delay: Duration::from_millis(20),
        ..Spec::new(env!("CARGO_BIN_EXE_fake-worker"), ready)
    }
}

async fn next(events: &mut UnboundedReceiver<Event>) -> Event {
    timeout(Duration::from_secs(10), events.recv())
        .await
        .expect("an event in time")
        .expect("a running supervisor")
}

async fn until<T>(
    events: &mut UnboundedReceiver<Event>,
    mut pick: impl FnMut(Event) -> Option<T>,
) -> T {
    loop {
        if let Some(found) = pick(next(events).await) {
            return found;
        }
    }
}

async fn ready(events: &mut UnboundedReceiver<Event>) -> u32 {
    until(events, |e| match e {
        Event::Ready { pid, .. } => Some(pid),
        _ => None,
    })
    .await
}

/// `ps` also shows a zombie, so an empty answer proves that the process is collected.
fn exists(pid: u32) -> bool {
    let out = std::process::Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    !out.stdout.is_empty()
}

#[tokio::test]
async fn json_handshake_and_lines_then_a_clean_stop() {
    let (worker, mut events) = Worker::start(spec(Ready::Json, &["json"])).await.unwrap();
    let (pid, line) = until(&mut events, |e| match e {
        Event::Ready { pid, line } => Some((pid, line.unwrap())),
        _ => None,
    })
    .await;
    assert_eq!(line["port"], 4242);
    worker.write("olá");
    until(&mut events, |e| {
        (e == Event::Output("echo olá".into())).then_some(())
    })
    .await;
    assert!(exists(pid));
    let start = Instant::now();
    worker.stop().await;
    assert!(!exists(pid), "no process and no zombie");
    assert!(start.elapsed() < Duration::from_millis(300), "no SIGKILL");
}

#[tokio::test]
async fn ready_as_a_word_on_the_output() {
    let (worker, mut events) = Worker::start(spec(Ready::Output, &["word"])).await.unwrap();
    ready(&mut events).await;
    worker.stop().await;
}

#[tokio::test]
async fn ready_on_the_error_output_with_audio_frames() {
    let (worker, mut events) = Worker::start(spec(Ready::Error, &["frames"]))
        .await
        .unwrap();
    let mut frames = vec![];
    until(&mut events, |e| {
        if let Event::Frame(channel, audio) = e {
            frames.push((channel, audio));
        }
        (frames.len() == 2).then_some(())
    })
    .await;
    assert_eq!(
        frames,
        [
            (Channel::Mic, vec![1, 0, 2, 0]),
            (Channel::System, vec![3, 0])
        ]
    );
    worker.stop().await;
}

#[tokio::test]
async fn ready_when_the_port_answers() {
    let port = {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        free.local_addr().unwrap().port()
    };
    let (worker, mut events) = Worker::start(spec(Ready::Port(port), &["port", &port.to_string()]))
        .await
        .unwrap();
    ready(&mut events).await;
    worker.stop().await;
}

#[tokio::test]
async fn a_failed_start_names_the_cause() {
    let start = async |args: &[&str]| Worker::start(spec(Ready::Json, args)).await.err().unwrap();
    match start(&["refuse"]).await {
        StartError::Exited { code, last } => {
            assert_eq!(code, Some(2));
            assert!(last.contains("unrecognized arguments"), "{last}");
        }
        other => panic!("{other}"),
    }
    match start(&["report"]).await {
        StartError::Reported(text) => assert_eq!(text, "no model"),
        other => panic!("{other}"),
    }
    let missing = Worker::start(Spec::new("/no/such/helper", Ready::Json)).await;
    assert!(matches!(missing, Err(StartError::Spawn(_))));
}

#[tokio::test]
async fn a_silent_helper_ends_at_the_time_limit() {
    let mut silent = spec(Ready::Json, &["silent"]);
    silent.start_timeout = Duration::from_millis(200);
    let start = Instant::now();
    let result = Worker::start(silent).await;
    assert!(matches!(result, Err(StartError::Timeout(_))));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn starts_again_after_a_crash() {
    let (worker, mut events) = Worker::start(spec(Ready::Output, &["word"])).await.unwrap();
    let first = ready(&mut events).await;
    worker.write("crash");
    let exit = until(&mut events, |e| {
        matches!(e, Event::Exited { .. }).then_some(e)
    })
    .await;
    assert_eq!(
        exit,
        Event::Exited {
            code: Some(7),
            restart_in: Some(Duration::from_millis(20))
        }
    );
    let second = ready(&mut events).await;
    assert_ne!(first, second);
    assert!(!exists(first));
    worker.write("still here");
    until(&mut events, |e| {
        (e == Event::Output("echo still here".into())).then_some(())
    })
    .await;
    worker.stop().await;
    assert!(!exists(second));
}

#[tokio::test]
async fn gives_up_after_the_last_restart() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("started");
    let mut once = spec(Ready::Output, &["once", file.to_str().unwrap()]);
    once.restarts = 2;
    let (worker, mut events) = Worker::start(once).await.unwrap();
    worker.write("crash");
    let mut waits = vec![];
    until(&mut events, |e| {
        if let Event::Exited { restart_in, .. } = e {
            waits.push(restart_in.map(|d| d.as_millis()));
        }
        (waits.last() == Some(&None)).then_some(())
    })
    .await;
    assert_eq!(waits, [Some(20), Some(40), None]);
    worker.stop().await; // also after the end
}

#[tokio::test]
async fn a_helper_that_is_done_stays_stopped() {
    let (worker, mut events) = Worker::start(spec(Ready::Output, &["word"])).await.unwrap();
    worker.write("done");
    let exit = until(&mut events, |e| {
        matches!(e, Event::Exited { .. }).then_some(e)
    })
    .await;
    assert_eq!(
        exit,
        Event::Exited {
            code: Some(0),
            restart_in: None
        }
    );
    worker.stop().await;
}

#[tokio::test]
async fn a_stop_during_the_wait_for_a_restart_is_immediate() {
    let mut slow = spec(Ready::Output, &["word"]);
    slow.restart_delay = Duration::from_secs(60);
    let (worker, mut events) = Worker::start(slow).await.unwrap();
    worker.write("crash");
    until(&mut events, |e| {
        matches!(e, Event::Exited { .. }).then_some(())
    })
    .await;
    timeout(Duration::from_secs(5), worker.stop())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_helper_that_reads_nothing_still_stops() {
    let (worker, mut events) = Worker::start(spec(Ready::Output, &["stubborn"]))
        .await
        .unwrap();
    let pid = ready(&mut events).await;
    worker.write("x".repeat(1 << 20)); // more than a pipe holds
    timeout(Duration::from_secs(5), worker.stop())
        .await
        .unwrap();
    assert!(!exists(pid));
}

/// The MLX worker is a PyInstaller program: the process with the model is a child of the helper.
#[tokio::test]
async fn a_stop_also_ends_the_children_of_the_helper() {
    let (worker, mut events) = Worker::start(spec(Ready::Output, &["stubborn", "family"]))
        .await
        .unwrap();
    let child = until(&mut events, |e| match e {
        Event::Output(line) => line.strip_prefix("child ").map(|n| n.parse().unwrap()),
        _ => None,
    })
    .await;
    let leader = ready(&mut events).await;
    assert!(exists(child) && exists(leader));
    worker.stop().await;
    assert!(!exists(leader));
    gone(child).await;
}

#[tokio::test]
async fn a_dropped_worker_stops_its_helper() {
    let (worker, mut events) = Worker::start(spec(Ready::Output, &["word"])).await.unwrap();
    let pid = ready(&mut events).await;
    drop(worker);
    gone(pid).await;
}

/// macOS collects a process whose parent is gone. That takes a moment.
async fn gone(pid: u32) {
    for _ in 0..100 {
        if !exists(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("process {pid} is still there");
}
