//! The program itself, run without a terminal: what it says, and what it
//! leaves behind.
#![cfg(unix)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use support::{Fixture, fixture};

#[expect(
    clippy::disallowed_methods,
    reason = "runs dbrs, and a shell to signal it and its queries: no database's CLI"
)]
fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    command
}

fn dbrs(fixture: &Fixture) -> Command {
    let mut command = command(env!("CARGO_BIN_EXE_dbrs"));
    command.arg(fixture.path());
    command
}

fn message_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn without_a_terminal_it_says_that_it_needs_one() {
    let output = dbrs(&fixture()).output().unwrap();
    let message = message_of(&output);
    assert_eq!(output.status.code(), Some(1), "{message}");
    assert!(message.contains("needs a terminal"), "{message}");
    assert!(output.stdout.is_empty());
}

/// A signal that ends dbrs ends its queries too: each is a process of its own.
#[test]
fn a_signal_ends_the_queries_with_dbrs() {
    for signal in ["HUP", "TERM", "INT"] {
        let fixture = fixture();
        let mark = fixture.folder().join("query");
        let slow = fixture.folder().join("slow-duckdb");
        // Its version is right, and its first query never ends.
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in *-version*) echo v9.9.9; exit;; esac\n\
             echo $$ > '{mark}.part'; mv '{mark}.part' '{mark}'; exec sleep 60\n",
            mark = mark.display()
        );
        std::fs::write(&slow, script).unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut program = dbrs(&fixture)
            .arg("--duckdb")
            .arg(&slow)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let query = read_when_there(&mark);
        send(signal, &program.id().to_string());
        wait_for_the_end(&mut program, signal);
        let ends = Instant::now() + Duration::from_secs(5);
        while send("0", &query) {
            if Instant::now() > ends {
                send("KILL", &query);
                panic!("{signal}: the query lived on");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Whether the process took the signal; `0` asks whether it is there.
fn send(signal: &str, process: &str) -> bool {
    let status = command("/bin/kill")
        .args([&format!("-{signal}"), process])
        .stderr(Stdio::null())
        .status();
    status.unwrap().success()
}

fn read_when_there(path: &Path) -> String {
    let ends = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            return text.trim().to_string();
        }
        assert!(Instant::now() < ends, "no query started");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_the_end(program: &mut Child, signal: &str) {
    let ends = Instant::now() + Duration::from_secs(20);
    while program.try_wait().unwrap().is_none() {
        if Instant::now() > ends {
            program.kill().unwrap();
            panic!("{signal}: dbrs lived on");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
