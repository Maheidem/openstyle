//! A false helper for the tests. The first argument is what it does.

use std::{
    io::{BufRead, Write},
    process::{Command, exit},
    thread::sleep,
    time::Duration,
};

fn say(text: &str) {
    println!("{text}");
}

/// Answers each line, and stops when the input closes: the parent is gone.
fn serve() -> ! {
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        match line.as_str() {
            "crash" => exit(7),
            "done" => exit(0),
            text => say(&format!("echo {text}")),
        }
    }
    exit(0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args[0].as_str() {
        "json" => {
            say("loading"); // a line that is not JSON
            say(r#"{"type":"ready","port":4242}"#);
            serve()
        }
        "word" => {
            say("READY");
            serve()
        }
        "frames" => {
            eprintln!("DEVICE x");
            eprintln!("READY");
            let mut out = std::io::stdout();
            out.write_all(b"M\x04\0\0\0\x01\0\x02\0S\x02\0\0\0\x03\0")
                .unwrap();
            out.flush().unwrap();
            serve()
        }
        "port" => {
            let _port = std::net::TcpListener::bind(("127.0.0.1", args[1].parse::<u16>().unwrap()));
            serve()
        }
        "refuse" => {
            eprintln!("error: unrecognized arguments: --new");
            eprintln!("failed to run the script");
            exit(2)
        }
        "report" => {
            say(r#"{"type":"error","error":"no model"}"#);
            sleep(Duration::from_secs(60));
        }
        "silent" => sleep(Duration::from_secs(60)),
        // Ignores the closed input. With "family", it also starts a process of its own.
        "stubborn" => {
            // Nobody waits for the child: the test looks at what the supervisor does with it.
            #[allow(clippy::zombie_processes)]
            if args.get(1).is_some_and(|a| a == "family") {
                let child = Command::new("/bin/sleep").arg("60").spawn().unwrap();
                say(&format!("child {}", child.id()));
            }
            say("READY");
            sleep(Duration::from_secs(60));
        }
        // Ready the first time only. The file is the memory between two starts.
        "once" => {
            if std::fs::File::create_new(&args[1]).is_err() {
                exit(9);
            }
            say("READY");
            serve()
        }
        other => panic!("{other}"),
    }
}
