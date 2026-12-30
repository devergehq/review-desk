//! `serve --from-app`, with this test as the Millryte app — DEV-1643.
//!
//! Each test opens two listeners as the app does, starts the binary with copies of them, and
//! writes the start line. **Nothing here is the developer's**: the store, the home folder, the
//! lock, Allele and every program on the path belong to the test.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::Desk;
use serde_json::{json, Value};
use tempfile::TempDir;

/// The same open file under a number no program opens by itself, so that finding the number in
/// a child means that the child was given this file.
fn high(file: impl Into<OwnedFd>) -> OwnedFd {
    let file: OwnedFd = file.into();
    // SAFETY: `file` is open, and the new number has one owner.
    unsafe {
        let number = libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 100);
        assert!(number >= 100, "{}", std::io::Error::last_os_error());
        OwnedFd::from_raw_fd(number)
    }
}

/// The two listeners the app holds, on one port.
struct Listeners {
    both: [TcpListener; 2],
    port: u16,
}

impl Listeners {
    fn open() -> Self {
        for _ in 0..50 {
            let four = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = four.local_addr().unwrap().port();
            if let Ok(six) = TcpListener::bind(("::1", port)) {
                return Listeners {
                    both: [high(four).into(), high(six).into()],
                    port,
                };
            }
        }
        panic!("no port free on both addresses");
    }

    fn numbers(&self) -> [i32; 2] {
        [self.both[0].as_raw_fd(), self.both[1].as_raw_fd()]
    }

    fn addresses(&self) -> [SocketAddr; 2] {
        [
            ([127, 0, 0, 1], self.port).into(),
            ([0, 0, 0, 0, 0, 0, 0, 1], self.port).into(),
        ]
    }

    fn start_line(&self) -> Value {
        json!({
            "agreement": 1,
            "ports": self.numbers(),
            "address": format!("http://review-desk.localhost:{}", self.port),
            "hostname": null,
            "changes": true,
            "end_sign_ins": false,
        })
    }
}

/// The app, and the tool it started.
struct App {
    listeners: Listeners,
    child: Child,
    /// The only write end of the tool's standard input.
    pipe: Option<ChildStdin>,
    /// A home folder of the test's own, short enough for a socket's path.
    home: Arc<TempDir>,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn home() -> Arc<TempDir> {
    let home = tempfile::Builder::new()
        .prefix("rd")
        .tempdir_in("/tmp")
        .unwrap();
    Arc::new(home)
}

/// The binary, told nothing yet. `configure` changes the command before it runs.
fn launch(desk: &Desk, home: Arc<TempDir>, configure: impl FnOnce(&mut Command)) -> App {
    let listeners = Listeners::open();
    let out = |name| std::fs::File::create(home.path().join(name)).unwrap();
    let mut command = Command::new(assert_cmd::cargo::cargo_bin("review-desk"));
    command
        .args(["serve", "--from-app"])
        .env("REVIEW_DESK_DB", desk.db())
        .env("REVIEW_DESK_RULEBOOK", "")
        .env("HOME", home.path())
        // Millryte's socket is looked for under the user's own home, whatever `HOME` says.
        .env("REVIEW_DESK_FAKE_ALLELE_HOME", home.path())
        .env_remove("MILLRYTE_SAFE_MODE")
        .env_remove("MILLRYTE_LOCK_FD")
        .stdin(Stdio::piped())
        .stdout(out("out"))
        .stderr(out("err"));
    configure(&mut command);
    inherit(&mut command, listeners.numbers().to_vec());
    let mut child = command.spawn().unwrap();
    App {
        pipe: child.stdin.take(),
        listeners,
        child,
        home,
    }
}

/// Let the child, and no other program this test starts, have these open files.
fn inherit(command: &mut Command, numbers: Vec<i32>) {
    // SAFETY: `fcntl` is async-signal-safe, and nothing here allocates.
    unsafe {
        command.pre_exec(move || {
            for number in &numbers {
                libc::fcntl(*number, libc::F_SETFD, 0);
            }
            Ok(())
        });
    }
}

/// Started, told how to run, and answering.
fn start(desk: &Desk) -> App {
    start_with(desk, home(), |_| {}, |_| {})
}

fn start_with(
    desk: &Desk,
    home: Arc<TempDir>,
    configure: impl FnOnce(&mut Command),
    line: impl FnOnce(&mut Value),
) -> App {
    let mut app = launch(desk, home, configure);
    let mut start = app.listeners.start_line();
    line(&mut start);
    app.say(&start);
    eventually("the tool answers", || {
        app.try_ask(0, "GET", "/health", &[], "")
            .is_some_and(|answer| answer.starts_with("HTTP/1.1 200"))
    });
    app
}

impl App {
    fn say(&mut self, line: &Value) {
        writeln!(self.pipe.as_mut().unwrap(), "{line}").unwrap();
    }

    /// The start line, for a program that may refuse before it reads one. If it has ended
    /// already this fails, and its exit code says why, as for the real app.
    fn say_if_it_still_runs(&mut self, line: &Value) {
        let line = format!("{line}\n");
        match self.pipe.as_mut().unwrap().write_all(line.as_bytes()) {
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
            written => written.unwrap(),
        }
    }

    /// Return once the program waits for its start line, however long it took to get there. By
    /// then it has looked at `mac.json`, as every command does first, and listens to SIGTERM.
    fn wait_until_it_reads(&mut self) {
        // More than a pipe holds, so somebody has to read. JSON may begin with spaces.
        let spaces = " ".repeat(1 << 20);
        let pipe = self.pipe.as_mut().unwrap();
        pipe.write_all(spaces.as_bytes()).unwrap();
    }

    fn host(&self) -> String {
        format!("review-desk.localhost:{}", self.listeners.port)
    }

    /// One request to the tool's own name, at one of the two addresses.
    fn ask(&self, at: usize, method: &str, path: &str, body: &str) -> String {
        let origin = format!("http://{}", self.host());
        self.try_ask(at, method, path, &[("Origin", &origin)], body)
            .expect("an answer")
    }

    fn try_ask(
        &self,
        at: usize,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Option<String> {
        ask(
            self.listeners.addresses()[at],
            &self.host(),
            method,
            path,
            headers,
            body,
        )
    }

    fn health(&self) -> (String, Value) {
        let answer = self.ask(0, "GET", "/health", "");
        (status(&answer).to_string(), body(&answer))
    }

    fn signal(&self, signal: i32) {
        // SAFETY: the number of a child this test started and has not waited for.
        unsafe { libc::kill(self.child.id() as i32, signal) };
    }

    /// Wait for it to end by itself, and say with what and how long it took.
    fn ended(&mut self) -> (Option<i32>, Duration) {
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(15) {
            if let Some(status) = self.child.try_wait().unwrap() {
                return (status.code(), began.elapsed());
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("it did not end; it said: {}", self.said());
    }

    /// Everything it has printed, on either stream.
    fn said(&self) -> String {
        ["out", "err"]
            .map(|name| std::fs::read_to_string(self.home.path().join(name)).unwrap())
            .concat()
    }
}

fn ask(
    at: SocketAddr,
    host: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Option<String> {
    let mut socket = TcpStream::connect(at).ok()?;
    socket
        .set_read_timeout(Some(Duration::from_secs(15)))
        .ok()?;
    let headers: String = headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect();
    // In one write: a refusal sent before the body arrived would reset the connection.
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n{headers}\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(request.as_bytes()).ok()?;
    let mut answer = String::new();
    socket.read_to_string(&mut answer).ok()?;
    Some(answer)
}

fn status(answer: &str) -> &str {
    answer.split_whitespace().nth(1).unwrap_or_default()
}

fn header<'a>(answer: &'a str, wanted: &str) -> Option<&'a str> {
    answer
        .split("\r\n\r\n")
        .next()?
        .lines()
        .filter_map(|line| line.split_once(": "))
        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
        .map(|(_, value)| value)
}

fn body(answer: &str) -> Value {
    let (_, body) = answer.split_once("\r\n\r\n").unwrap();
    serde_json::from_str(body).unwrap_or_else(|error| panic!("{error}: {answer}"))
}

fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !holds() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// A program of the test's own.
fn program(app_home: &TempDir, name: &str, script: &str) -> PathBuf {
    let path = app_home.path().join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A rulebook that takes a while, so that `GET /rules` does. It leaves a file called
/// `asked` when it is run.
fn slow_rulebook(home: &TempDir, seconds: &str) -> PathBuf {
    program(
        home,
        "rulebook",
        &format!(
            "touch {}/asked; sleep {seconds}; echo '{{\"list\":[]}}'",
            home.path().display()
        ),
    )
}

/* ------------------------------- Part 1: ports and names ------------------------------- */

#[test]
fn each_name_is_answered_as_the_agreement_says_at_both_addresses() {
    let desk = Desk::new();
    let app = start_with(
        &desk,
        home(),
        |_| {},
        |line| line["hostname"] = json!("app.review-desk.local"),
    );
    let port = app.listeners.port;
    let own = app.host();
    let (at_own, at_name) = (format!("http://{own}"), "https://app.review-desk.local");

    for at in app.listeners.addresses() {
        let get = |host: &str| ask(at, host, "GET", "/api/v1/inbox?a=1", &[], "").unwrap();
        // `401` is an answer: the names are right, and this change needs the sign-in.
        let change = |host: &str, origin: Option<&str>| {
            let headers: Vec<_> = origin.iter().map(|origin| ("Origin", *origin)).collect();
            let answer = ask(at, host, "POST", "/api/v1/reviews", &headers, "{}").unwrap();
            status(&answer).to_string()
        };

        assert_eq!(status(&get(&own)), "200", "{at}");
        assert_eq!(change(&own, Some(&at_own)), "401");
        assert_eq!(
            change(&own, Some(at_name)),
            "400",
            "the other name's origin"
        );
        assert_eq!(change(&own, Some("https://evil.example")), "400");
        assert_eq!(change(&own, None), "400", "a change says where it is from");

        assert_eq!(status(&get("app.review-desk.local")), "200");
        assert_eq!(change("app.review-desk.local", Some(at_name)), "401");
        assert_eq!(change("app.review-desk.local", Some(&at_own)), "400");
        assert_eq!(change("app.review-desk.local", None), "400");

        for loopback in ["127.0.0.1", "localhost", "[::1]"] {
            let host = format!("{loopback}:{port}");
            let sent_on = get(&host);
            assert_eq!(status(&sent_on), "307", "{host}");
            assert_eq!(
                header(&sent_on, "location"),
                Some(format!("{at_own}/api/v1/inbox?a=1").as_str())
            );
            assert_eq!(header(&sent_on, "cache-control"), Some("no-store"));
            for path in ["/", "/health"] {
                let sent_on = ask(at, &host, "GET", path, &[], "").unwrap();
                assert_eq!(status(&sent_on), "307", "{host}{path}");
            }
            assert_eq!(change(&host, Some(&format!("http://{host}"))), "403");
            assert_eq!(change(&host, Some(&at_own)), "403");
        }

        for other in [
            "evil.example".to_string(),
            "review-desk.localhost".to_string(),
            format!("review-desk.localhost:{}", port ^ 1),
            format!("floor.localhost:{port}"),
            format!("127.0.0.1:{}", port ^ 1),
        ] {
            assert_eq!(status(&get(&other)), "400", "{other}");
            assert_eq!(change(&other, Some(&at_own)), "400", "{other}");
        }
    }
}

/// Millryte takes a `403` as "nothing was done". `crates/server/tests/page_changes.rs` holds the
/// other answers that say so.
#[test]
fn a_change_sent_to_another_address_is_refused_before_any_write() {
    let desk = Desk::new();
    let app = start(&desk);
    let store = rusqlite::Connection::open(desk.db()).unwrap();
    // It moves when another connection writes.
    let written = || -> i64 {
        store
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .unwrap()
    };
    let before = written();
    let host = format!("127.0.0.1:{}", app.listeners.port);
    let changes = include_str!("../../../docs/page-changes.txt").lines();
    for line in changes {
        let (method, path) = line.split_once(' ').unwrap();
        let path = path
            .split('/')
            .map(|part| if part.starts_with('{') { "1" } else { part })
            .collect::<Vec<_>>()
            .join("/");
        let at = app.listeners.addresses()[0];
        let refused = ask(at, &host, method, &path, &[], "{}").unwrap();
        assert_eq!(status(&refused), "403", "{line}: {refused}");
        assert_eq!(body(&refused)["code"], "wrong_address", "{line}");
        assert_eq!(written(), before, "{line} wrote before a 403");
    }
}

/// Every wrong first line, with listeners that work, so that only what is named is wrong.
#[test]
fn a_wrong_start_line_or_listener_ends_with_64_and_says_why() {
    type Wrong = fn(&mut Value, &Listeners);
    let cases: &[(&str, Wrong, &str)] = &[
        (
            "another agreement",
            |line, _| line["agreement"] = json!(2),
            "agreement 2",
        ),
        (
            "no agreement",
            |line, _| line["agreement"] = Value::Null,
            "agreement null",
        ),
        (
            "no ports",
            |line, _| line["ports"] = json!([]),
            "start line",
        ),
        (
            "no changes",
            |line, _| line["changes"] = Value::Null,
            "start line",
        ),
        (
            "standard output",
            |line, _| line["ports"][0] = json!(1),
            "not a listener",
        ),
        (
            "nothing open",
            |line, _| line["ports"][1] = json!(250),
            "not a listening socket",
        ),
        (
            "the same one twice",
            |line, open| line["ports"] = json!([open.numbers()[0], open.numbers()[0]]),
            "both listeners",
        ),
        (
            "the other way round",
            |line, open| line["ports"] = json!([open.numbers()[1], open.numbers()[0]]),
            "not 127.0.0.1",
        ),
        (
            "another port",
            |line, open| {
                line["address"] = json!(format!("http://review-desk.localhost:{}", open.port ^ 1))
            },
            "listens on",
        ),
        (
            "another tool",
            |line, open| line["address"] = json!(format!("http://floor.localhost:{}", open.port)),
            "address",
        ),
        (
            "a copy, not in safe mode",
            |line, open| line["address"] = json!(format!("http://dd-1.localhost:{}", open.port)),
            "safe mode",
        ),
        (
            "a hostname that is none",
            |line, _| line["hostname"] = json!("a b"),
            "hostname",
        ),
    ];
    for (what, wrong, why) in cases {
        let desk = Desk::new();
        let mut app = launch(&desk, home(), |_| {});
        let mut line = app.listeners.start_line();
        wrong(&mut line, &app.listeners);
        app.say(&line);
        assert_eq!(app.ended().0, Some(64), "{what}: {}", app.said());
        let said = app.said();
        assert!(said.lines().last().unwrap().contains(why), "{what}: {said}");
        assert!(!desk.db().exists(), "{what}: it opened the store");
    }

    let desk = Desk::new();
    let mut app = launch(&desk, home(), |_| {});
    app.say(&json!("not an object"));
    assert_eq!(app.ended().0, Some(64));
}

/// The names a copy may have, in safe mode, each with listeners that work.
#[test]
fn a_copy_has_a_name_of_its_own_and_a_trial_takes_no_changes() {
    let try_as = |name: &str, changes: bool, hostname: Value| {
        let desk = Desk::new();
        let mut app = launch(&desk, home(), |command| {
            command.env("MILLRYTE_SAFE_MODE", "1");
        });
        let mut line = app.listeners.start_line();
        line["address"] = json!(format!("http://{name}.localhost:{}", app.listeners.port));
        line["changes"] = json!(changes);
        line["hostname"] = hostname;
        app.say(&line);
        (desk, app)
    };

    for (name, changes, hostname) in [
        ("review-desk", true, Value::Null),
        ("floor", false, Value::Null),
        ("drafting-desk", true, Value::Null),
        ("rulebook", true, Value::Null),
        ("-dd", true, Value::Null),
        ("a.b", true, Value::Null),
        ("dd-1643", true, json!("app.review-desk.local")),
        ("review-desk", false, json!("app.review-desk.local")),
    ] {
        let (_desk, mut app) = try_as(name, changes, hostname);
        assert_eq!(app.ended().0, Some(64), "{name}: {}", app.said());
    }

    let (_desk, app) = try_as("dd-1643", true, Value::Null);
    let host = format!("dd-1643.localhost:{}", app.listeners.port);
    let at = app.listeners.addresses()[0];
    let health = || ask(at, &host, "GET", "/health", &[], "");
    eventually("the copy answers", || {
        health().is_some_and(|answer| status(&answer) == "200")
    });
    assert_eq!(body(&health().unwrap())["changes"], true);
    assert_eq!(body(&health().unwrap())["safe_mode"], true);

    let (_desk, mut trial) = try_as("review-desk", false, Value::Null);
    eventually("the trial answers", || {
        trial
            .try_ask(0, "GET", "/health", &[], "")
            .is_some_and(|answer| status(&answer) == "200")
    });
    trial.say(&json!({ "changes": true }));
    thread::sleep(Duration::from_millis(300));
    assert_eq!(trial.health().1["changes"], false, "a trial stays as it is");
}

/// The app shares the listeners, and so their mode. One silent connection on a blocking
/// socket would stop everything else.
#[test]
fn a_silent_connection_stops_nobody_when_the_app_made_the_listener_blocking() {
    let desk = Desk::new();
    let app = start(&desk);
    for (at, listener) in app.listeners.both.iter().enumerate() {
        listener.set_nonblocking(false).unwrap();
        let silent = TcpStream::connect(app.listeners.addresses()[at]).unwrap();
        thread::sleep(Duration::from_millis(200));
        let mut socket = TcpStream::connect(app.listeners.addresses()[1 - at]).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        // In one write: a refusal sent before the body arrived would reset the connection.
        let request = format!(
            "GET /health HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            app.host()
        );
        socket.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        socket
            .read_to_string(&mut answer)
            .expect("an answer while the other connection says nothing");
        assert_eq!(status(&answer), "200");
        drop(silent);
    }
}

/// `gh` gets neither listener nor the lock. The rulebook, another of the four tools, gets the
/// lock and no listener.
#[test]
fn a_program_it_starts_holds_no_listener_and_only_the_rulebook_holds_the_lock() {
    let desk = Desk::new();
    ask_a_question(&desk);
    let home = home();
    std::fs::create_dir(home.path().join(".millryte")).unwrap();
    let lock = high(std::fs::File::create(home.path().join(".millryte/lock")).unwrap());
    let number = lock.as_raw_fd();
    let list = format!("ls /dev/fd > {}/$(basename $0).fds", home.path().display());
    let rulebook = program(
        &home,
        "rulebook",
        &format!("{list}; echo '{{\"list\":[]}}'"),
    );
    program(&home, "gh", &format!("{list}; exit 1"));
    let path = format!("{}:/usr/bin:/bin", home.path().display());

    let app = start_with(
        &desk,
        home.clone(),
        |command| {
            command
                .env("REVIEW_DESK_RULEBOOK", &rulebook)
                .env("PATH", path)
                .env("MILLRYTE_LOCK_FD", number.to_string());
            inherit(command, vec![number]);
        },
        |_| {},
    );
    assert_eq!(status(&app.ask(0, "GET", "/api/v1/rules", "")), "200");
    let held = |name: &str| -> Vec<i32> {
        std::fs::read_to_string(home.path().join(name))
            .unwrap()
            .lines()
            .filter_map(|line| line.trim().parse().ok())
            .collect()
    };
    let rulebook = held("rulebook.fds");
    assert!(rulebook.contains(&number), "no lock: {rulebook:?}");
    for listener in app.listeners.numbers() {
        assert!(!rulebook.contains(&listener), "{listener} in {rulebook:?}");
    }

    // Every command keeps the lock from what it starts, and `harvest` starts `gh`.
    let mut harvest = Command::new(assert_cmd::cargo::cargo_bin("review-desk"));
    harvest
        .args(["harvest", "--review", "1"])
        .env("REVIEW_DESK_DB", desk.db())
        .env("HOME", home.path())
        .env("PATH", format!("{}:/usr/bin:/bin", home.path().display()))
        .env("MILLRYTE_LOCK_FD", number.to_string());
    inherit(&mut harvest, vec![number]);
    let _ = harvest.output().unwrap();
    let gh = held("gh.fds");
    assert!(!gh.contains(&number), "gh holds the lock: {gh:?}");
}

/* ------------------------------------ Part 2: stopping ------------------------------------ */

#[test]
fn it_ends_with_0_when_the_app_goes_before_a_start_line() {
    let desk = Desk::new();
    let mut app = launch(&desk, home(), |_| {});
    drop(app.pipe.take());
    assert_eq!(app.ended().0, Some(0));

    let mut app = launch(&desk, home(), |_| {});
    write!(app.pipe.as_mut().unwrap(), "{{\"agreement\":1").unwrap();
    drop(app.pipe.take());
    assert_eq!(app.ended().0, Some(0), "a line cut off is no line");

    let mut app = launch(&desk, home(), |_| {});
    app.wait_until_it_reads();
    app.signal(libc::SIGTERM);
    assert_eq!(app.ended().0, Some(0));
    assert!(!desk.db().exists());
}

#[test]
fn it_finishes_the_answer_it_is_giving_and_ends_with_0() {
    let ways: [fn(&mut App); 3] = [
        |app| drop(app.pipe.take()),
        |app| app.signal(libc::SIGTERM),
        // Both at once, and again: nothing more happens.
        |app| {
            app.signal(libc::SIGTERM);
            drop(app.pipe.take());
            thread::sleep(Duration::from_millis(200));
            app.signal(libc::SIGTERM);
        },
    ];
    for stop in ways {
        let desk = Desk::new();
        let home = home();
        let slow = slow_rulebook(&home, "1.2");
        let mut app = start_with(
            &desk,
            home.clone(),
            |command| {
                command.env("REVIEW_DESK_RULEBOOK", slow);
            },
            |_| {},
        );
        let (at, host) = (app.listeners.addresses()[0], app.host());
        let asked = thread::spawn(move || ask(at, &host, "GET", "/api/v1/rules", &[], ""));
        eventually("the slow request runs", || {
            home.path().join("asked").exists()
        });

        stop(&mut app);
        let (code, _) = app.ended();
        let answer = asked.join().unwrap().expect("the whole answer");
        assert_eq!(status(&answer), "200");
        assert!(body(&answer)["rulebook"].is_object(), "{answer}");
        assert_eq!(code, Some(0), "{}", app.said());
    }
}

#[test]
fn it_does_not_wait_past_three_seconds_for_an_answer_or_for_allele() {
    let desk = Desk::new();
    let home = home();
    // An Allele that takes every connection and never answers.
    std::fs::create_dir(home.path().join(".allele")).unwrap();
    let socket = home.path().join(".allele/control.sock");
    let allele = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let reached = Arc::new(Mutex::new(Vec::new()));
    let keep = reached.clone();
    thread::spawn(move || {
        for stream in allele.incoming() {
            keep.lock().unwrap().push(stream);
        }
    });
    ask_a_question(&desk);
    std::os::unix::fs::symlink(desk.dir(), home.path().join(".review-desk")).unwrap();

    let slow = slow_rulebook(&home, "30");
    let mut app = start_with(
        &desk,
        home.clone(),
        |command| {
            command.env("REVIEW_DESK_RULEBOOK", slow);
        },
        |_| {},
    );
    let (at, host) = (app.listeners.addresses()[0], app.host());
    thread::spawn(move || ask(at, &host, "GET", "/api/v1/rules", &[], ""));
    // The first sweep is fifteen seconds after the start.
    eventually("Allele is asked", || !reached.lock().unwrap().is_empty());

    drop(app.pipe.take());
    let (code, took) = app.ended();
    assert_eq!(code, Some(0));
    assert!(took < Duration::from_secs(4), "it took {took:?}");
}

/// A question a session has not read, which the handover would give to Allele.
fn ask_a_question(desk: &Desk) {
    use review_desk_store::{NewReview, ReviewLayerName};
    let store = desk.store();
    let review = store
        .create_review(NewReview {
            repo: "acme/portal".to_string(),
            pr: 7,
            head_sha: "c0ffee1".to_string(),
            round: 1,
            session_id: Some("session-1".to_string()),
            ..Default::default()
        })
        .unwrap();
    store
        .ask_session(review.id, ReviewLayerName::Draft, "Why?")
        .unwrap();
}

/* ------------------------------- Part 3: health and use ------------------------------- */

#[test]
fn health_says_what_the_agreement_asks_and_reads_the_store_each_time() {
    let desk = Desk::new();
    ask_a_question(&desk);
    let app = start(&desk);
    for at in [0, 1] {
        let answer = app.ask(at, "GET", "/health", "");
        assert_eq!(status(&answer), "200");
        let health = body(&answer);
        assert_eq!(
            health,
            json!({
                "agreement": 1,
                "tool": "review-desk",
                "version": env!("CARGO_PKG_VERSION"),
                "status": "ok",
                "pid": app.child.id(),
                "store": {
                    "path": desk.db().display().to_string(),
                    "version": review_desk_store::newest_version(),
                    "counts": {
                        "reviews": 1, "findings": 0, "briefs": 0, "drafts": 0, "rules": 0,
                        "review_messages": 1,
                    },
                },
                "safe_mode": false,
                "changes": true,
                "last_use": null,
                "unsent": false,
            })
        );
    }

    let version = review_desk_store::newest_version() + 1;
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute_batch(&format!("PRAGMA user_version = {version}"))
        .unwrap();
    assert_eq!(app.health().1["store"]["version"], version, "read again");
}

/// Copies of evidence files that a killed command left half made go once the app lets it take
/// changes.
#[test]
fn a_start_removes_copies_that_were_left_half_made() {
    let desk = Desk::new();
    drop(desk.store());
    let copies = desk.dir().join("evidence-files");
    let (half, kept) = (copies.join("half"), copies.join("kept"));
    for folder in [&half, &kept] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(half.with_extension("unfinished"), "review-desk.db").unwrap();

    // Before changes are taken the store may still be put back, so nothing is removed.
    let mut app = start_with(&desk, home(), |_| {}, |line| line["changes"] = json!(false));
    app.health();
    assert!(half.is_dir());
    app.say(&json!({ "changes": true }));
    eventually("the half made copy goes", || {
        !half.exists() && !half.with_extension("unfinished").exists()
    });
    drop(app);

    std::fs::create_dir_all(&half).unwrap();
    std::fs::write(half.with_extension("unfinished"), "review-desk.db").unwrap();
    let app = start(&desk);
    app.health();
    assert!(!half.exists());
    assert!(!half.with_extension("unfinished").exists());
    assert!(kept.is_dir(), "it has no mark");
}

#[test]
fn health_fails_when_the_store_cannot_be_read() {
    let break_it: [fn(&Desk); 3] = [
        |desk| std::fs::set_permissions(desk.db(), std::fs::Permissions::from_mode(0o000)).unwrap(),
        |desk| std::fs::remove_file(desk.db()).unwrap(),
        |desk| {
            std::fs::rename(desk.db(), desk.dir().join("moved")).unwrap();
            std::fs::copy(desk.dir().join("moved"), desk.db()).unwrap();
        },
    ];
    for broken in break_it {
        let desk = Desk::new();
        let app = start(&desk);
        broken(&desk);
        let (code, health) = app.health();
        assert_eq!(code, "503", "{health}");
        assert_eq!(health["status"], "failing");
        assert!(
            health["error"].as_str().unwrap().contains("cannot be read"),
            "{health}"
        );
        assert_eq!(health["tool"], "review-desk");
    }
}

#[test]
fn a_page_reports_use_without_a_sign_in_and_only_a_page_can() {
    let desk = Desk::new();
    let mut app = start(&desk);
    let own = format!("http://{}", app.host());

    for (headers, sent) in [
        (vec![], r#"{"unsent":true}"#),
        (
            vec![("Origin", "https://evil.example")],
            r#"{"unsent":true}"#,
        ),
        (vec![("Origin", own.as_str())], "{}"),
        (vec![("Origin", own.as_str())], "text"),
    ] {
        let refused = app.try_ask(0, "POST", "/use", &headers, sent).unwrap();
        assert_eq!(status(&refused), "400", "{headers:?} {sent}");
    }
    assert_eq!(app.health().1["last_use"], Value::Null);

    // During an update too: it changes no record.
    app.say(&json!({ "changes": false }));
    eventually("changes stop", || app.health().1["changes"] == false);
    let used = app.ask(0, "POST", "/use", r#"{"unsent":true}"#);
    assert_eq!(status(&used), "204");
    assert_eq!(used.split_once("\r\n\r\n").unwrap().1, "");
    let health = app.health().1;
    let last_use = health["last_use"].as_str().unwrap();
    assert!(
        last_use.len() == 20 && last_use.ends_with('Z'),
        "{last_use}"
    );
    assert_eq!(health["unsent"], true);

    app.ask(0, "POST", "/use", r#"{"unsent":false}"#);
    assert_eq!(app.health().1["unsent"], false);
}

/* ------------------------------- The lines sent later ------------------------------- */

#[test]
fn a_line_turns_changes_off_and_on_again() {
    let desk = Desk::new();
    let mut app = start_with(&desk, home(), |_| {}, |line| line["changes"] = json!(false));
    let change = |app: &App| app.ask(0, "POST", "/api/v1/reviews", "{}");
    let refused = change(&app);
    assert_eq!(status(&refused), "503");
    assert_eq!(header(&refused, "retry-after"), Some("5"));
    assert_eq!(body(&refused)["message"], "updating, try again in a moment");

    app.pipe.as_mut().unwrap().write_all(b"not json\n").unwrap();
    app.say(&json!({ "changes": true, "later": "a field nobody knows yet" }));
    eventually("changes are taken", || status(&change(&app)) == "401");
}

/// What an agent can see when the developer clicks Review Desk in the menu: nothing of the link.
///
/// The app is not on this machine, or did not ask for this ticket, so no link is given out.
/// That one is given to the app alone is `crates/server/src/link.rs`'s own test.
#[test]
fn an_open_shows_the_link_to_nobody() {
    let desk = Desk::new();
    let mut app = start(&desk);
    app.say(&json!({ "open": "a-ticket-nobody-gave-out" }));
    eventually("it says that it was not sent", || {
        app.said().contains("not sent")
    });

    let said = app.said();
    assert_eq!(said.lines().count(), 1, "one line: {said}");
    let everything = said + &app.health().1.to_string();
    assert!(!everything.contains("sign-in="), "{everything}");
    let long_hex = everything
        .split(|character: char| !character.is_ascii_hexdigit())
        .find(|run| run.len() >= 32);
    assert_eq!(long_hex, None, "a token: {everything}");
    assert_eq!(app.health().0, "200", "and it goes on");
}

/* ------------------------------- Parts 5 and 6: the store ------------------------------- */

#[test]
fn a_store_it_must_not_open_ends_with_78_and_is_not_touched() {
    // The default store, in safe mode.
    let desk = Desk::new();
    let home = home();
    std::fs::create_dir(home.path().join(".review-desk")).unwrap();
    let default = home.path().join(".review-desk/review-desk.db");
    review_desk_store::Store::open(&default).unwrap();
    let before = std::fs::read(&default).unwrap();
    let mut app = launch(&desk, home.clone(), |command| {
        command
            .env("MILLRYTE_SAFE_MODE", "1")
            .env("REVIEW_DESK_DB", &default);
    });
    let mut line = app.listeners.start_line();
    line["changes"] = json!(false);
    app.say(&line);
    assert_eq!(app.ended().0, Some(78));
    assert!(app.said().contains("safe mode: "), "{}", app.said());
    assert_eq!(std::fs::read(&default).unwrap(), before);

    // A store from a newer version.
    desk.store();
    let newer = review_desk_store::newest_version() + 1;
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute_batch(&format!("PRAGMA user_version = {newer}"))
        .unwrap();
    let before = std::fs::read(desk.db()).unwrap();
    let mut app = launch(&desk, home, |_| {});
    let line = app.listeners.start_line();
    app.say(&line);
    assert_eq!(app.ended().0, Some(78));
    assert!(
        app.said().ends_with(&format!(
            "this store is version {newer}, and Review Desk {} reads up to {}. \
             Nothing was changed. Update Review Desk.\n",
            env!("CARGO_PKG_VERSION"),
            newer - 1
        )),
        "{}",
        app.said()
    );
    assert_eq!(std::fs::read(desk.db()).unwrap(), before);
}

/// 78, because starting it again would not help.
#[test]
fn a_store_that_a_test_build_made_ends_with_78_and_is_unchanged() {
    let desk = Desk::new();
    drop(review_desk_store::Store::open_at_version(desk.db(), 34).unwrap());
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute_batch("CREATE TABLE review_takings (id INTEGER); PRAGMA user_version = 35")
        .unwrap();
    let before = std::fs::read(desk.db()).unwrap();
    let mut app = launch(&desk, home(), |_| {});
    let line = app.listeners.start_line();
    app.say(&line);
    assert_eq!(app.ended().0, Some(78), "{}", app.said());
    assert!(app.said().contains("test build"), "{}", app.said());
    assert_eq!(std::fs::read(desk.db()).unwrap(), before);
}

#[test]
fn no_other_option_goes_with_it() {
    for option in [
        ["--port", "0"],
        ["--hostname", "app.review-desk.local"],
        ["--allele-socket", "/tmp/none"],
    ] {
        Desk::new()
            .command()
            .args(["serve", "--from-app"])
            .args(option)
            .assert()
            .code(1);
    }
}

/* ------------------------------- Several Macs ------------------------------- */

const TOWER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LAPTOP: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Say in this home folder which role the Mac has.
fn mac_json(home: &TempDir, said: &Value) {
    let folder = home.path().join(".millryte");
    std::fs::create_dir_all(&folder).unwrap();
    // Whole or not at all, as the app writes it.
    std::fs::write(folder.join("new"), said.to_string()).unwrap();
    std::fs::rename(folder.join("new"), folder.join("mac.json")).unwrap();
}

fn records(id: &str, name: &str) -> Value {
    json!({ "format": 1, "role": "records", "id": id, "name": name, "macs": [] })
}

fn joined() -> Value {
    json!({ "format": 1, "role": "joined", "id": LAPTOP, "name": "Laptop",
            "records": { "id": TOWER, "name": "Tower" }, "macs": [] })
}

/// Started as this Mac, or without saying which.
fn start_on(desk: &Desk, home: &Arc<TempDir>, mac: Value, changes: bool) -> App {
    start_with(
        desk,
        home.clone(),
        |_| {},
        |line| {
            line["mac"] = mac;
            line["changes"] = json!(changes);
        },
    )
}

/// What `macs` holds, without opening the store in a way that writes.
fn macs(desk: &Desk) -> Vec<(String, String, bool)> {
    let store = rusqlite::Connection::open(desk.db()).unwrap();
    let mut rows = store
        .prepare("SELECT id, name, has_unnamed_rows FROM macs ORDER BY id")
        .unwrap();
    let found = rows
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap();
    found.map(Result::unwrap).collect()
}

#[test]
fn a_mac_that_was_never_joined_notes_nothing_and_health_does_not_mention_macs() {
    let desk = Desk::new();
    let app = start(&desk);
    assert_eq!(app.health().1.get("old_rows_mac"), None);
    assert!(macs(&desk).is_empty());
}

#[test]
fn the_mac_of_the_old_rows_is_noted_before_health_first_answers() {
    let desk = Desk::new();
    let home = home();
    mac_json(&home, &records(TOWER, "Tower"));
    let app = start_on(
        &desk,
        &home,
        json!({ "id": TOWER, "name": "Old name" }),
        true,
    );
    assert_eq!(app.health().1["old_rows_mac"], TOWER);
    // The name in mac.json is newer than the one in the start line.
    assert_eq!(
        macs(&desk),
        [(TOWER.to_string(), "Tower".to_string(), true)]
    );
}

#[test]
fn without_changes_nothing_is_noted_until_the_app_switches_them_on() {
    let desk = Desk::new();
    let home = home();
    mac_json(&home, &records(TOWER, "Tower"));
    let mut app = start_on(&desk, &home, json!({ "id": TOWER, "name": "Tower" }), false);
    app.ask(0, "GET", "/api/v1/inbox", "");
    let health = app.health().1;
    assert!(health.as_object().unwrap().contains_key("old_rows_mac"));
    assert_eq!(health["old_rows_mac"], Value::Null);
    assert!(macs(&desk).is_empty(), "nothing was written");

    app.say(&json!({ "changes": true }));
    eventually("it is noted without any use", || macs(&desk).len() == 1);
    assert_eq!(app.health().1["old_rows_mac"], TOWER);
}

/// The log names what failed, and the other one is done all the same.
#[test]
fn a_mac_that_cannot_be_noted_does_not_keep_half_made_copies() {
    let desk = Desk::new();
    drop(desk.store());
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON macs
             BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
        )
        .unwrap();
    let half = desk.dir().join("evidence-files/half");
    std::fs::create_dir_all(&half).unwrap();
    std::fs::write(half.with_extension("unfinished"), "review-desk.db").unwrap();
    let home = home();
    mac_json(&home, &records(TOWER, "Tower"));
    let app = start_on(&desk, &home, json!({ "id": TOWER, "name": "Tower" }), true);
    assert!(!half.exists());
    let said = app.said();
    assert!(said.contains("the Mac was not noted: "), "{said}");
    assert!(!said.contains("copies of evidence files"), "{said}");
}

#[test]
fn a_start_line_for_another_mac_or_a_malformed_one_opens_no_store() {
    let ends = |said: Option<Value>, mac: Value| {
        let desk = Desk::new();
        let home = home();
        if let Some(said) = said {
            mac_json(&home, &said);
        }
        let mut app = launch(&desk, home, |_| {});
        let mut line = app.listeners.start_line();
        line["mac"] = mac;
        app.say_if_it_still_runs(&line);
        let code = app.ended().0;
        assert!(!desk.db().exists(), "a store was made");
        code
    };
    let tower = || json!({ "id": TOWER, "name": "Tower" });
    assert_eq!(ends(Some(records(LAPTOP, "Laptop")), tower()), Some(78));
    assert_eq!(ends(Some(joined()), tower()), Some(78));
    assert_eq!(ends(Some(json!({ "format": 2 })), tower()), Some(78));
    assert_eq!(ends(None, tower()), Some(78), "nothing to compare with");
    // Also when the line does not name a Mac at all.
    assert_eq!(ends(Some(joined()), Value::Null), Some(78));
    for id in ["x", "", &TOWER[1..], &TOWER.to_uppercase()] {
        let named = json!({ "id": id, "name": "Tower" });
        assert_eq!(ends(Some(records(TOWER, "Tower")), named), Some(64), "{id}");
    }
}

#[test]
fn a_running_server_whose_mac_is_another_one_now_answers_nothing_but_503() {
    for (mac, after) in [
        (
            json!({ "id": TOWER, "name": "Tower" }),
            records(LAPTOP, "Laptop"),
        ),
        (json!({ "id": TOWER, "name": "Tower" }), joined()),
        (json!({ "id": TOWER, "name": "Tower" }), json!("broken")),
        // Started without a Mac in its line, and joined since.
        (Value::Null, joined()),
    ] {
        let desk = Desk::new();
        let home = home();
        mac_json(&home, &records(TOWER, "Tower"));
        let app = start_on(&desk, &home, mac, true);
        let before = std::fs::read(desk.db()).unwrap();

        mac_json(&home, &after);
        for path in ["/health", "/", "/api/v1/inbox"] {
            assert_eq!(
                status(&app.ask(0, "GET", path, "")),
                "503",
                "{path} after {after}"
            );
        }
        assert_eq!(
            status(&app.ask(0, "POST", "/use", "{\"unsent\":true}")),
            "503"
        );
        assert_eq!(std::fs::read(desk.db()).unwrap(), before, "after {after}");

        mac_json(&home, &records(TOWER, "Tower"));
        assert_eq!(app.health().0, "200", "it is this Mac again");
    }
}

#[test]
fn a_copy_in_safe_mode_starts_as_any_mac_and_reads_no_role() {
    let desk = Desk::new();
    drop(desk.store());
    let home = home();
    mac_json(&home, &joined());
    let app = start_with(
        &desk,
        home,
        |command| {
            command.env("MILLRYTE_SAFE_MODE", "1");
        },
        |line| {
            line["mac"] = json!({ "id": LAPTOP, "name": "Laptop" });
            line["changes"] = json!(false);
        },
    );
    let health = app.health().1;
    assert!(health.as_object().unwrap().contains_key("old_rows_mac"));
    assert_eq!(health["old_rows_mac"], Value::Null);
    assert!(macs(&desk).is_empty());
}

/// **Without Macs it asks Allele as ever, and with them Millryte**, which is told the Mac. Both
/// sockets are there each time. Only a test build can be pointed at them.
#[cfg(feature = "fake-allele")]
#[test]
fn it_asks_millryte_about_sessions_only_where_macs_are_joined() {
    for mac in [None, Some(TOWER)] {
        let desk = Desk::new();
        ask_a_question(&desk);
        let home = home();
        let (heard, asked) = std::sync::mpsc::channel();
        for name in [".allele/control.sock", ".millryte/sessions.sock"] {
            let socket = home.path().join(name);
            std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
            let listener = UnixListener::bind(&socket).unwrap();
            std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
            let heard = heard.clone();
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let mut line = String::new();
                    std::io::BufRead::read_line(&mut std::io::BufReader::new(&stream), &mut line)
                        .unwrap();
                    let _ = heard.send((name, serde_json::from_str::<Value>(&line).unwrap()));
                    let state = json!({ "session_id": "session-1", "state": "running" });
                    let _ = writeln!(
                        &stream,
                        "{}",
                        json!({ "result": "status", "session": state })
                    );
                }
            });
        }
        // The store in the home folder that the sockets are in.
        std::os::unix::fs::symlink(desk.dir(), home.path().join(".review-desk")).unwrap();
        if mac.is_some() {
            mac_json(&home, &records(TOWER, "Tower"));
        }
        let said = mac.map_or(Value::Null, |id| json!({ "id": id, "name": "Tower" }));
        let app = start_with(
            &desk,
            home.clone(),
            |_| {},
            |line| {
                if mac.is_some() {
                    line["mac"] = said;
                }
            },
        );
        let shown = body(&app.ask(0, "GET", "/api/v1/reviews/1/session", ""));
        assert_eq!(shown["reading"]["status"], "running", "{shown}");
        let (name, request) = asked.recv().unwrap();
        match mac {
            None => {
                assert_eq!(name, ".allele/control.sock");
                assert!(request.get("mac").is_none() && shown.get("session_mac").is_none());
            }
            Some(id) => {
                assert_eq!(name, ".millryte/sessions.sock");
                assert_eq!(request["mac"], id);
                assert_eq!(shown["session_mac"], "Tower");
            }
        }
    }
}

/// Millryte, or Allele where no Macs are joined, is asked for the store in the user's own home
/// folder alone, also when the socket is there.
#[cfg(feature = "fake-allele")]
#[test]
fn a_server_with_another_store_calls_neither_millryte_nor_allele() {
    for (joined, own_store) in [(true, false), (true, true), (false, false), (false, true)] {
        let desk = Desk::new();
        ask_a_question(&desk);
        let home = home();
        if joined {
            mac_json(&home, &records(TOWER, "Tower"));
        }
        if own_store {
            std::os::unix::fs::symlink(desk.dir(), home.path().join(".review-desk")).unwrap();
        }
        let socket = home.path().join(match joined {
            true => ".millryte/sessions.sock",
            false => ".allele/control.sock",
        });
        std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
        let (heard, asked) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming() {
                // Hung up at once: being called is what counts.
                let _ = heard.send(stream.is_ok());
            }
        });

        let mac = match joined {
            true => json!({ "id": TOWER, "name": "Tower" }),
            false => Value::Null,
        };
        let app = start_on(&desk, &home, mac, joined);
        // The page's answer comes after the server has asked, if it asks anybody.
        let shown = body(&app.ask(0, "GET", "/api/v1/reviews/1/session", ""));
        assert_eq!(asked.try_recv().is_ok(), own_store, "{joined}: {shown}");
        assert_eq!(shown["reading"].is_null(), !own_store, "{shown}");
    }
}

/// Whom to ask about sessions is chosen at the start. **A server from before Macs were joined
/// would ask Allele here about a session on another Mac**, and hear that it is gone.
#[test]
fn a_server_from_before_macs_were_joined_answers_nothing_until_it_is_started_again() {
    let desk = Desk::new();
    let home = home();
    let app = start_with(&desk, home.clone(), |_| {}, |_| {});
    assert_eq!(app.health().0, "200");
    mac_json(&home, &records(TOWER, "Tower"));
    for path in ["/health", "/api/v1/inbox"] {
        assert_eq!(status(&app.ask(0, "GET", path, "")), "503", "{path}");
    }
    assert!(macs(&desk).is_empty());
    drop(app);
    let app = start_with(&desk, home.clone(), |_| {}, |_| {});
    assert_eq!(app.health().1["old_rows_mac"], TOWER);
}

/// The app starts this and only then says the first line. **In between the Mac may have been
/// joined to another**, and then no store is opened.
#[test]
fn a_mac_that_is_joined_before_the_start_line_opens_no_store() {
    let desk = Desk::new();
    let home = home();
    let mut app = launch(&desk, home.clone(), |_| {});
    app.wait_until_it_reads();
    mac_json(&home, &joined());
    let line = app.listeners.start_line();
    app.say(&line);
    assert_eq!(app.ended().0, Some(78), "{}", app.said());
    assert!(!desk.db().exists());
}
