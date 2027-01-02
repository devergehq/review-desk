//! Safe mode, and what stays as it was without the Millryte app — DEV-1643.
//!
//! **Every program Review Desk could run is a trap here**: `gh`, `git`, `floor`, `open` and
//! `rulebook` each write a file when they are run, and a socket stands where Allele's would.
#![cfg(unix)]

mod common;

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::Desk;
use review_desk_store::{Actor, NewDraft, NewFinding, NewReview, ReviewEvent, ReviewLayerName};
use serde_json::Value;
use tempfile::TempDir;

/// A home folder of the test's own, with the traps in it.
struct Trapped {
    home: TempDir,
    allele: UnixListener,
}

impl Trapped {
    fn new() -> Self {
        // Under `/tmp`, because a socket's path has to be short.
        let home = tempfile::Builder::new()
            .prefix("rd")
            .tempdir_in("/tmp")
            .unwrap();
        for program in ["gh", "git", "floor", "open", "rulebook"] {
            let path = home.path().join(program);
            let ran = home.path().join("ran");
            std::fs::write(
                &path,
                format!("#!/bin/sh\necho \"{program} $*\" >> {}\n", ran.display()),
            )
            .unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::create_dir(home.path().join(".allele")).unwrap();
        let socket = home.path().join(".allele/control.sock");
        let allele = UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
        allele.set_nonblocking(true).unwrap();
        Trapped { home, allele }
    }

    fn command(&self, db: Option<&Path>, safe_mode: &str) -> Command {
        let mut command = Command::new(assert_cmd::cargo::cargo_bin("review-desk"));
        command
            .env("HOME", self.home.path())
            .env("REVIEW_DESK_FAKE_ALLELE_HOME", self.home.path())
            // A server ends with this program, even when that is killed.
            .env("REVIEW_DESK_ENDS_WITH", std::process::id().to_string())
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.home.path().display()),
            )
            .env("MILLRYTE_SAFE_MODE", safe_mode)
            .env_remove("REVIEW_DESK_DB")
            .env_remove("REVIEW_DESK_RULEBOOK")
            .env_remove("RULEBOOK_DB")
            .stdin(Stdio::null());
        if let Some(db) = db {
            command.env("REVIEW_DESK_DB", db);
        }
        command
    }

    fn assert_nothing_happened(&self, after: &str) {
        let ran = std::fs::read_to_string(self.home.path().join("ran")).unwrap_or_default();
        assert_eq!(ran, "", "{after} ran a program");
        assert!(self.allele.accept().is_err(), "{after} reached Allele");
    }
}

fn said(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Review 1: linked to a session, asked something, with a finding and an approved draft.
fn busy(desk: &Desk) {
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
        .unwrap()
        .id;
    store
        .add_finding(
            review,
            NewFinding {
                claim: "It loses the row.".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_draft(review, NewDraft::ready("The approach fits."))
        .unwrap();
    let shown = store.draft_shown(review).unwrap();
    store
        .approve_draft(
            review,
            ReviewEvent::RequestChanges,
            Actor::Developer,
            &shown,
        )
        .unwrap();
    store
        .ask_session(review, ReviewLayerName::Draft, "Why?")
        .unwrap();
}

/// Every command but `serve`, as it could be typed. `-` reads standard input, which is empty.
const COMMANDS: &[&str] = &[
    "db path",
    "db version",
    "review open --repo acme/portal --pr 8 --head c0ffee2",
    "review link --review 1 --session session-1",
    "review find --repo acme/portal --pr 7",
    "review requested --repo acme/portal --pr 9 --requested-at 1760000000",
    "review nit-ticket --review 1 --ticket DEV-1",
    "review fresh-session --review 1 --declined no",
    "review out-of-play --repo acme/portal --pr 7 --reason draft",
    "review in-play --repo acme/portal --pr 7",
    "review show --review 1",
    "review take --repo acme/portal --pr 9 --head c0ffee3 --session session-1",
    "review release --review 1",
    "brief put --review 1 --file -",
    "brief problem-statement --review 1",
    "layer set --review 1 --layer 1 --state done",
    "draft put --review 1 --file -",
    "draft show --review 1",
    "draft versions --review 1",
    "draft handover --review 1",
    "draft posted --review 1 --github-review 5",
    "repo pr-assets --repo acme/portal",
    "evidence put --review 1 --file -",
    "evidence show --review 1",
    "evidence gather",
    "finding add --review 1 --file -",
    "finding edit --review 1 --finding F1 --evidence E-1",
    "finding link --review 1 --finding F1 --github-comment 5",
    "finding carry --review 1 --from 1 --finding F1 --status fixed --by session",
    "finding became --review 1 --finding F1 --status fixed --by session",
    "finding set --review 1 --finding F1 --disposition held_back",
    "finding search --rule R7 --repo acme/portal",
    "outcome add --review 1 --finding F1 --kind posted --by session",
    "provenance sources --review 1 --file -",
    "provenance criteria --review 1 --file -",
    "provenance changes --review 1 --file -",
    "provenance lint --review 1 --file -",
    "provenance show --review 1",
    "round list --repo acme/portal --pr 7",
    "rules list --repo acme/portal",
    "rules propose --statement s --prevents p --stages review --scope acme/portal --finding 1/F1",
    "post 1 --session session-1 --go-ahead-at 1763700000",
    "message list",
    "message read --review 1 --seq 1",
    "message reply --review 1 --step draft --body Because.",
    "work list",
    "mcp",
];

/// The two that read GitHub, which is allowed when a command asks for it. They run `gh`.
const READS_GITHUB: [&str; 2] = ["harvest", "round commits"];

/// Every command `--help` names, so that a new one has to be added above.
fn in_the_help(under: &[String], found: &mut BTreeSet<String>) {
    let output = Command::new(assert_cmd::cargo::cargo_bin("review-desk"))
        .args(under)
        .arg("--help")
        .output()
        .unwrap();
    let help = String::from_utf8(output.stdout).unwrap();
    let Some((_, commands)) = help.split_once("\nCommands:\n") else {
        found.insert(under.join(" "));
        return;
    };
    for line in commands.lines().take_while(|line| !line.is_empty()) {
        let name = line.split_whitespace().next().unwrap();
        if name != "help" && line.starts_with("  ") && !line.starts_with("   ") {
            in_the_help(&[under, &[name.to_string()]].concat(), found);
        }
    }
}

#[test]
fn no_command_leaves_the_copy_in_safe_mode() {
    let mut named = BTreeSet::new();
    in_the_help(&[], &mut named);
    let mut listed: BTreeSet<String> = COMMANDS
        .iter()
        .map(|line| {
            line.split_whitespace()
                .take_while(|word| !word.starts_with("--") && *word != "1")
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    listed.insert("serve".to_string());
    listed.extend(READS_GITHUB.map(str::to_string));
    assert_eq!(listed, named, "a command is missing from this test");

    let trapped = Trapped::new();
    for line in COMMANDS {
        let desk = Desk::new();
        busy(&desk);
        let output = trapped
            .command(Some(&desk.db()), "1")
            .args(line.split_whitespace())
            .output()
            .unwrap();
        let said = said(&output);
        assert!(!said.contains("Usage:"), "{line} never ran: {said}");
        trapped.assert_nothing_happened(line);
    }
}

#[test]
fn what_is_refused_says_safe_mode_and_records_nothing() {
    let trapped = Trapped::new();
    let desk = Desk::new();
    busy(&desk);
    let before = std::fs::read(desk.db()).unwrap();
    for line in [
        "post 1 --session session-1 --go-ahead-at 1763700000",
        "rules propose --statement s --prevents p --stages review --scope acme/portal --finding 1/F1",
        "serve --port 0 --allele-socket /tmp/none",
    ] {
        let output = trapped
            .command(Some(&desk.db()), "1")
            .args(line.split_whitespace())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{line}");
        assert!(said(&output).contains("safe mode: "), "{line}: {}", said(&output));
        assert!(std::fs::read(desk.db()).unwrap() == before, "{line} wrote");
        trapped.assert_nothing_happened(line);
    }
}

#[test]
fn the_default_store_is_refused_however_it_is_named() {
    for there in [true, false] {
        let trapped = Trapped::new();
        let home = trapped.home.path();
        let folder = home.join(".review-desk");
        let default = folder.join("review-desk.db");
        let mut names: Vec<Option<PathBuf>> = vec![
            None,
            Some(PathBuf::new()),
            Some(default.clone()),
            Some(home.join(".review-desk/../.review-desk/review-desk.db")),
            // Not there, so nobody can say yet where the `..` after it leads.
            Some(home.join(".missing/../.review-desk/review-desk.db")),
            Some(format!("file:{}", default.display()).into()),
            Some(format!("file:{}?mode=ro", default.display()).into()),
        ];
        std::os::unix::fs::symlink(&folder, home.join("folder")).unwrap();
        std::os::unix::fs::symlink(&default, home.join("link")).unwrap();
        names.push(Some(home.join("folder/review-desk.db")));
        names.push(Some(home.join("link")));
        if cfg!(target_os = "macos") {
            names.push(Some(home.join(".Review-Desk/REVIEW-DESK.db")));
            names.push(Some(home.join(".review-de\u{17f}k/review-desk.db")));
        }
        if there {
            std::fs::create_dir(&folder).unwrap();
            review_desk_store::Store::open(&default).unwrap();
            std::fs::hard_link(&default, home.join("second-name")).unwrap();
            names.push(Some(home.join("second-name")));
        }
        let before = there.then(|| std::fs::read(&default).unwrap());

        for name in names {
            for command in [
                "db version",
                "work list",
                "review open --repo a/b --pr 1 --head c0ffee1",
            ] {
                let output = trapped
                    .command(name.as_deref(), "1")
                    .args(command.split_whitespace())
                    .output()
                    .unwrap();
                assert_eq!(output.status.code(), Some(1), "{name:?} {command}");
                assert!(
                    said(&output).contains("safe mode: "),
                    "{name:?}: {}",
                    said(&output)
                );
            }
        }
        if let Some(before) = before {
            assert!(std::fs::read(&default).unwrap() == before);
            assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        } else {
            assert!(!folder.exists(), "it made the default folder");
        }

        let output = trapped
            .command(None, "1")
            .args(["db", "path"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "it named a default");

        // The same command without safe mode uses it, and with `0` or nothing in the variable.
        for off in ["", "0"] {
            let output = trapped
                .command(None, off)
                .args(["db", "version"])
                .output()
                .unwrap();
            assert!(output.status.success(), "{}", said(&output));
        }
    }
}

/// Without `HOME` nobody can say which store is the real one, so none is opened.
#[test]
fn no_store_is_opened_when_there_is_no_home_to_compare_it_with() {
    let trapped = Trapped::new();
    let store = trapped.home.path().join(".review-desk/review-desk.db");
    review_desk_store::Store::open(&store).unwrap();
    let before = std::fs::read(&store).unwrap();
    let open = |safe_mode: &str, home: Option<&str>| {
        let mut command = trapped.command(Some(&store), safe_mode);
        command.env_remove("HOME").env_remove("USERPROFILE");
        command.envs(home.map(|home| ("HOME", home)));
        command
            .args("review open --repo a/b --pr 1 --head c0ffee1".split_whitespace())
            .output()
            .unwrap()
    };
    for home in [None, Some("")] {
        let output = open("1", home);
        assert_eq!(output.status.code(), Some(1), "{home:?}");
        assert!(said(&output).contains("safe mode: "), "{}", said(&output));
        assert!(std::fs::read(&store).unwrap() == before, "{home:?}");
    }
    // By hand a named store needs no home.
    let output = open("0", None);
    assert!(output.status.success(), "{}", said(&output));
}

/// `serve` as a person runs it, but with nothing on its standard input.
struct Served {
    child: Child,
    port: u16,
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serve(trapped: &Trapped, db: &Path, safe_mode: &str) -> Served {
    let mut child = trapped
        .command(Some(db), safe_mode)
        .args(["serve", "--port", "0", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
    std::io::BufRead::read_line(&mut out, &mut line).unwrap();
    let said: Value = serde_json::from_str(&line).unwrap();
    let address = said["serve"]["address"].as_str().unwrap();
    let port = address.rsplit(':').next().unwrap().parse().unwrap();
    Served { child, port }
}

impl Served {
    fn ask(&self, host: &str, method: &str, path: &str, body: &str) -> String {
        let mut socket = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        // In one write: a refusal sent before the body arrived would reset the connection.
        let request = format!("{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nOrigin: http://{host}:{port}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
            port = self.port,
        );
        socket.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        socket.read_to_string(&mut answer).unwrap();
        answer
    }
}

/// The sweep that gives questions to Allele runs every fifteen seconds, so this takes half a
/// minute. The same question without safe mode does reach Allele, or the wait would show
/// nothing.
#[test]
fn a_server_in_safe_mode_does_nothing_by_itself_for_two_sweeps() {
    let (safe, control) = (Trapped::new(), Trapped::new());
    let (desk, other) = (Desk::new(), Desk::new());
    busy(&desk);
    busy(&other);
    // By itself a server asks Allele only for the default store, and safe mode opens any but
    // that one. That safe mode asks nobody in any case: `crates/server/tests/safe_mode.rs`.
    std::os::unix::fs::symlink(other.dir(), control.home.path().join(".review-desk")).unwrap();
    let served = serve(&safe, &desk.db(), "1");
    let _control = serve(&control, &other.db(), "0");
    let began = Instant::now();
    for path in [
        "/api/v1/reviews/1/session",
        "/api/v1/rules",
        "/api/v1/inbox",
    ] {
        served.ask("127.0.0.1", "GET", path, "");
    }
    while began.elapsed() < Duration::from_secs(32) {
        std::thread::sleep(Duration::from_millis(500));
    }
    safe.assert_nothing_happened("serve");
    assert!(control.allele.accept().is_ok(), "the control never swept");
}

#[test]
fn run_by_hand_it_stays_up_without_an_input_and_answers_as_before() {
    let trapped = Trapped::new();
    let desk = Desk::new();
    let mut served = serve(&trapped, &desk.db(), "0");
    for host in ["127.0.0.1", "localhost"] {
        let home = served.ask(host, "GET", "/api/v1/inbox", "");
        assert!(home.starts_with("HTTP/1.1 200"), "{host}: {home}");
        let health = served.ask(host, "GET", "/health", "");
        assert!(health.contains("\"tool\":\"review-desk\""), "{health}");
        let used = served.ask(host, "POST", "/use", "{\"unsent\":true}");
        assert!(used.starts_with("HTTP/1.1 204"), "{used}");
    }
    let health = served.ask("127.0.0.1", "GET", "/health", "");
    assert!(health.contains("\"unsent\":true"), "{health}");
    assert!(
        TcpStream::connect(("::1", served.port)).is_err(),
        "127.0.0.1 only"
    );
    std::thread::sleep(Duration::from_secs(1));
    assert!(served.child.try_wait().unwrap().is_none(), "it ended");
}

#[test]
fn a_copy_run_by_hand_takes_only_a_name_of_its_own() {
    let trapped = Trapped::new();
    let desk = Desk::new();
    for name in [
        "review-desk.localhost",
        "floor.localhost",
        "app.review-desk.local",
        "a.b.localhost",
    ] {
        let output = trapped
            .command(Some(&desk.db()), "1")
            .args(["serve", "--port", "0", "--hostname", name])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{name}: {}", said(&output));
        assert!(
            said(&output).contains("safe mode: "),
            "{name}: {}",
            said(&output)
        );
    }
    let mut child = trapped
        .command(Some(&desk.db()), "1")
        .args(["serve", "--port", "0", "--hostname", "dd-1643.localhost"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(1));
    let still_up = child.try_wait().unwrap().is_none();
    let _ = child.kill();
    let _ = child.wait();
    assert!(still_up, "a copy's own name was refused");
}
