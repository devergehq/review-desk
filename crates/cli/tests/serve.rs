//! `review-desk serve`: what it prints, and that the thing it printed is answering.
//!
//! The server itself is tested in `review-desk-server`. What is tested here is the
//! command: that it says where it is before it starts serving, that the address it names
//! is reachable, and that `--json` keeps its promise of one document.
//!
//! **The spawn is `common::serve`.** It lived here, and `stale_code_changed.rs` then needed
//! a server too — over a database the command line had seeded, which is a different
//! question from this file's. The helper moved rather than being copied, and the argument
//! for writing the child's output to a file rather than a pipe moved with it.

mod common;

use std::time::Duration;

use common::{get, serve, wait_for, Desk};

#[test]
fn serve_prints_its_url_and_answers_there() {
    let desk = Desk::new();
    let served = serve(&desk, false);
    let line = &served.line;

    assert!(
        line.contains("Review Desk is at http://127.0.0.1:"),
        "serve should say where it is; it said {line:?}"
    );

    let address = served.address();

    assert!(
        wait_for(&address),
        "nothing was listening at {address}, which serve had just printed"
    );

    let health = get(&address, "/api/v1/health");
    assert!(
        health.contains("200 OK") && health.contains("\"status\":\"ok\""),
        "the health endpoint should answer at the printed address: {health}"
    );

    let root = get(&address, "/");
    assert!(root.contains("200 OK"), "/ should answer: {root}");
}

#[test]
fn serve_binds_only_the_loopback_interface() {
    let desk = Desk::new();
    let served = serve(&desk, false);

    // The printed address is the whole promise: there is no flag to bind anywhere else,
    // and this asserts the command has not grown one.
    assert!(
        served.line.contains("http://127.0.0.1:"),
        "serve must bind 127.0.0.1; it printed {:?}",
        served.line
    );
}

#[test]
fn serve_with_json_prints_one_document() {
    let desk = Desk::new();
    let served = serve(&desk, true);
    let line = &served.line;

    let document: serde_json::Value =
        serde_json::from_str(line).unwrap_or_else(|error| panic!("{error}: {line:?}"));

    let serve = &document["serve"];
    assert!(
        serve["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("http://127.0.0.1:")),
        "the document should carry the URL: {document}"
    );
    assert_eq!(
        serve["database"],
        desk.db().display().to_string(),
        "the document should say which database is being served"
    );
    assert!(
        serve["front_end_embedded"].is_boolean(),
        "the document should say whether the dashboard is in this binary: {document}"
    );
}

#[test]
fn serve_refuses_a_port_already_taken() {
    let desk = Desk::new();
    let first = serve(&desk, true);
    let port = serde_json::from_str::<serde_json::Value>(&first.line).unwrap()["serve"]["address"]
        .as_str()
        .unwrap()
        .rsplit(':')
        .next()
        .unwrap()
        .to_string();

    // Exit 1, not 2: a port already in use is a request that was understood and refused,
    // not Review Desk being unable to run. The command line's exit codes rest on that
    // split and Locus's review worker treats 2 as a loud warning.
    let mut again = assert_cmd::Command::cargo_bin("review-desk").unwrap();
    let outcome = again
        .env("REVIEW_DESK_DB", desk.db())
        .args(["serve", "--port", &port])
        .timeout(Duration::from_secs(20))
        .assert()
        .failure();

    let code = outcome.get_output().status.code();
    assert_eq!(code, Some(1), "a taken port is a refusal, which is exit 1");

    drop(first);
}

#[test]
fn serve_is_in_the_help() {
    let desk = Desk::new();
    desk.command()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicates::str::contains("serve"));
}

/// **The sign-in link goes to a person's terminal and nowhere else** — DEV-1346.
///
/// This test's `serve` writes to a file, which is what an agent's shell, a log or a pipe is:
/// not a terminal. So the token must not be in what it printed, in either form, and the
/// line it prints instead says how the developer signs in.
#[test]
fn serve_prints_no_sign_in_token_when_nobody_is_at_a_terminal() {
    let desk = Desk::new();

    let served = serve(&desk, false);
    assert!(wait_for(&served.address()));
    let printed = served.printed();
    assert!(
        !printed.contains("#sign-in="),
        "the token was printed: {printed}"
    );
    assert!(
        printed.contains("run `review-desk serve` in your own terminal"),
        "serve should say how the developer signs in: {printed}"
    );

    let served = serve(&desk, true);
    assert!(wait_for(&served.address()));
    let printed = served.printed();
    assert!(
        !printed.contains("sign-in"),
        "--json carried the token: {printed}"
    );
}

/// **A binary not built for the end-to-end test takes no token from its environment.**
///
/// The test suite's binary is built without the `e2e` feature, so setting the variable must
/// not choose the token: the server makes its own, and the chosen one buys nothing.
#[test]
#[cfg(not(feature = "e2e"))]
fn the_end_to_end_token_variable_does_nothing_in_an_ordinary_build() {
    let desk = Desk::new();
    let chosen = "e".repeat(64);
    let served = common::serve_with(&desk, false, &[("REVIEW_DESK_E2E_TOKEN", &chosen)]);
    let address = served.address();
    assert!(wait_for(&address));

    let answer = common::post(
        &address,
        "/api/v1/developer/sign-in",
        &format!("{{\"token\":\"{chosen}\"}}"),
    );
    assert!(
        answer.contains("401"),
        "a token chosen through the environment signed in: {answer}"
    );
}

/// A server started by a shell that is then killed, and stopped at the end of the test.
#[cfg(unix)]
struct Orphan {
    pid: String,
    address: String,
    /// Stops the server when this program is killed before it can: it reads from a pipe that
    /// only this program holds open, and that closes with it.
    keeper: std::process::Child,
}

#[cfg(unix)]
impl Drop for Orphan {
    fn drop(&mut self) {
        let _ = std::process::Command::new("kill")
            .arg(&self.pid)
            .stderr(std::process::Stdio::null())
            .status();
        // Killed, not told: the server's process id is free for another program from here on.
        let _ = self.keeper.kill();
        let _ = self.keeper.wait();
    }
}

/// Start a server from a shell, see it outlast the pause in which a wrong one would end, and
/// kill the shell. `names_its_parent` says whether the shell gives the server its process id.
#[cfg(unix)]
fn orphan(desk: &Desk, names_its_parent: bool) -> Orphan {
    use std::process::{Command, Stdio};

    let out = tempfile::TempDir::new().unwrap();
    let said = out.path().join("said");
    let started = out.path().join("pid");
    let named = if names_its_parent {
        "export REVIEW_DESK_ENDS_WITH=$$;"
    } else {
        ""
    };
    let mut shell = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!(
            "{named} \"$0\" serve --port 0 --json > \"$1\" & echo $! > \"$2\"; read -r _"
        ))
        .arg(assert_cmd::cargo::cargo_bin("review-desk"))
        .args([&said, &started])
        .env("REVIEW_DESK_DB", desk.db())
        .env("REVIEW_DESK_RULEBOOK", "")
        .env_remove("REVIEW_DESK_ENDS_WITH")
        // Never written to. It closes when this program ends, and the shell ends with it.
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let first_line = |path: &std::path::Path| {
        for _ in 0..400 {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            if let Some((line, _)) = text.split_once('\n') {
                return line.to_string();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("nothing in {} after 20 seconds", path.display());
    };
    let pid = first_line(&started);
    let mut server = Orphan {
        keeper: Command::new("/bin/sh")
            .args(["-c", "read -r _; kill \"$0\"", &pid])
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        pid,
        address: String::new(),
    };
    let document: serde_json::Value = serde_json::from_str(&first_line(&said)).unwrap();
    server.address = document["serve"]["address"].as_str().unwrap().to_string();

    std::thread::sleep(Duration::from_secs(1));
    assert!(answers(&server.address), "it ended before its parent did");
    shell.kill().unwrap();
    shell.wait().unwrap();
    server
}

#[cfg(unix)]
fn answers(address: &str) -> bool {
    std::net::TcpStream::connect(address).is_ok()
}

#[test]
#[cfg(all(unix, any(feature = "e2e", feature = "fake-allele")))]
fn a_test_server_ends_when_the_program_that_started_it_is_killed() {
    let desk = Desk::new();
    let server = orphan(&desk, true);
    for _ in 0..200 {
        if !answers(&server.address) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the server was still answering ten seconds after its parent was killed");
}

/// **A server a person started never ends because its parent did.** An ordinary build has no
/// code for it, so not even the variable does it. A test build has to be told.
#[test]
#[cfg(unix)]
fn a_server_outlives_the_program_that_started_it() {
    let desk = Desk::new();
    let ordinary = !cfg!(any(feature = "e2e", feature = "fake-allele"));
    let server = orphan(&desk, ordinary);
    std::thread::sleep(Duration::from_secs(2));
    assert!(answers(&server.address), "it ended with its parent");
}

/// Where Macs are joined, a server started by hand asks Millryte as well, and only for the store
/// in the home folder that Millryte's socket is in.
#[cfg(all(unix, feature = "fake-allele"))]
#[test]
fn millryte_is_asked_only_for_the_store_in_the_users_own_home() {
    use common::serve_with;

    let desk = Desk::new();
    let mac = serde_json::json!({ "format": 1, "role": "records", "id": "a".repeat(64),
        "name": "Tower", "macs": [] });
    let own = tempfile::TempDir::new().unwrap();
    for home in [desk.dir(), own.path()] {
        std::fs::create_dir(home.join(".millryte")).unwrap();
        std::fs::write(home.join(".millryte/mac.json"), mac.to_string()).unwrap();
    }
    let asks = |home: &std::path::Path| {
        let served = serve_with(
            &desk,
            true,
            &[
                // Whatever `HOME` says.
                ("HOME", home.to_str().unwrap()),
                ("REVIEW_DESK_FAKE_ALLELE_HOME", own.path().to_str().unwrap()),
            ],
        );
        let said: serde_json::Value = serde_json::from_str(&served.line).unwrap();
        said["serve"]["allele_socket"].clone()
    };
    assert!(asks(desk.dir()).is_null(), "a made-up home folder");
    assert!(asks(own.path()).is_null(), "another store");

    std::os::unix::fs::symlink(desk.dir(), own.path().join(".review-desk")).unwrap();
    let socket = own.path().join(".millryte/sessions.sock");
    assert_eq!(asks(own.path()), socket.display().to_string());
}

/// Where no Macs are joined, a server started by hand asks Allele, and by itself only for the
/// default store of the home folder that Allele's socket is in.
#[cfg(unix)]
#[test]
fn allele_is_asked_for_the_default_store_or_where_the_user_says() {
    use common::serve_and;

    const NOBODY: &str = "no notice is sent: this is not the default store";
    let desk = Desk::new();
    let home = tempfile::TempDir::new().unwrap();
    let environment = [
        ("HOME", home.path().to_str().unwrap()),
        (
            "REVIEW_DESK_FAKE_ALLELE_HOME",
            home.path().to_str().unwrap(),
        ),
    ];
    let asks = |arguments: &[&str]| {
        let served = serve_and(&desk, true, &environment, arguments);
        let said: serde_json::Value = serde_json::from_str(&served.line).unwrap();
        said["serve"]["allele_socket"].clone()
    };
    let says = |arguments: &[&str]| {
        let served = serve_and(&desk, false, &environment, arguments);
        // The last line says how to sign in, and nobody is at a terminal here.
        for _ in 0..200 {
            if served.printed().contains("read-only here") {
                return served.printed();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("it did not say all of it: {}", served.printed());
    };

    assert!(asks(&[]).is_null(), "another store");
    assert_eq!(says(&[]).matches(NOBODY).count(), 1);
    let typed = home.path().join("typed.sock").display().to_string();
    let flag = ["--allele-socket", typed.as_str()];
    assert_eq!(asks(&flag), typed, "another store, and the user says whom");
    assert!(!says(&flag).contains(NOBODY));

    std::os::unix::fs::symlink(desk.dir(), home.path().join(".review-desk")).unwrap();
    let own = home.path().join(".allele/control.sock");
    assert_eq!(asks(&[]), own.display().to_string());
    assert!(!says(&[]).contains(NOBODY));
}
