//! `review take` and `review release`, as dispatchers call them -- DEV-2002.

mod common;

use std::process::{Command as Process, Stdio};

use common::{open_review, Desk};
use serde_json::{json, Value};

/// What the app hands over for a call from this Mac.
fn caller(mac: &str, name: &str, here: bool, session: Value) -> String {
    json!({
        "format": 1, "mac": mac, "mac_name": name, "here": here, "project": "portal",
        "workspace": "9f2c1a7b", "session": session, "agent": null, "sign_off": false,
        "call": "c-1",
    })
    .to_string()
}

/// Run a command as this caller. `None` is a Mac that was never joined.
fn run_as(desk: &Desk, caller: Option<&str>, arguments: &[&str]) -> (i32, Value) {
    let mut command = desk.command();
    command.env_remove("CLAUDE_CODE_SESSION_ID");
    command.env_remove("MILLRYTE_CALLER");
    if let Some(caller) = caller {
        command.env("MILLRYTE_CALLER", caller);
    }
    let output = command.args(arguments).arg("--json").output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    (
        output.status.code().unwrap(),
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{error}: {text:?}")),
    )
}

const TAKE: &[&str] = &[
    "review",
    "take",
    "--repo",
    "acme/portal",
    "--pr",
    "7",
    "--head",
    "aaa1111",
];

#[test]
fn of_many_processes_at_the_same_moment_one_gets_the_review() {
    const AT_ONCE: usize = 8;
    // A desk that does not hold the review, one that does, and one with no database yet.
    for round in 0..9 {
        let desk = Desk::new();
        match round % 3 {
            0 => drop(desk.store()),
            1 => drop(open_review(&desk, "acme/portal", "7", "aaa1111")),
            _ => {}
        }

        // Every process is started and waits on one pipe, and closing it lets them all go.
        let binary = assert_cmd::cargo::cargo_bin("review-desk");
        let (gate, open) = std::io::pipe().unwrap();
        let waiting: Vec<_> = (0..AT_ONCE)
            .map(|n| {
                Process::new("/bin/sh")
                    .args(["-c", "read _; exec \"$0\" \"$@\""])
                    .arg(&binary)
                    .args(TAKE)
                    .arg("--json")
                    .env("REVIEW_DESK_DB", desk.db())
                    .env(
                        "MILLRYTE_CALLER",
                        caller(&format!("key-{n}"), &format!("Mac {n}"), n == 0, json!("s")),
                    )
                    .stdin(gate.try_clone().unwrap())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        drop(gate);
        drop(open);

        let answers: Vec<(Option<i32>, Value)> = waiting
            .into_iter()
            .map(|child| {
                let output = child.wait_with_output().unwrap();
                let answer = serde_json::from_slice(&output.stdout)
                    .unwrap_or_else(|error| panic!("{error}: {output:?}"));
                (output.status.code(), answer)
            })
            .collect();

        let won: Vec<usize> = (0..AT_ONCE)
            .filter(|n| answers[*n].1["outcome"] == "taken")
            .collect();
        assert_eq!(won.len(), 1, "round {round}: {answers:#?}");
        let winner = format!("Mac {}", won[0]);
        for (code, answer) in &answers {
            assert_eq!(answer["taken"]["mac_name"], *winner, "{answer:#}");
            let expected = if answer["outcome"] == "taken" { 0 } else { 1 };
            assert_eq!(*code, Some(expected), "{answer:#}");
        }
        assert_eq!(
            desk.store().list_reviews("acme/portal", 7).unwrap().len(),
            1
        );
    }
}

#[test]
fn the_one_that_comes_second_is_told_which_mac_has_it_and_exits_1() {
    let desk = Desk::new();
    let laptop = caller("key-b", "Laptop", false, json!("s-b"));
    let studio = caller("key-a", "Studio", true, json!("s-a"));

    let (code, won) = run_as(&desk, Some(&laptop), TAKE);
    assert_eq!((code, &won["outcome"]), (0, &json!("taken")), "{won:#}");

    let (code, held) = run_as(&desk, Some(&studio), TAKE);
    assert_eq!(code, 1);
    assert_eq!(held["outcome"], "held");
    assert_eq!(held["error"]["code"], "held");
    assert_eq!(held["taken"]["mac_name"], "Laptop");
    assert_eq!(held["taken"]["same_mac"], false);

    let (code, again) = run_as(&desk, Some(&laptop), TAKE);
    assert_eq!((code, &again["outcome"]), (0, &json!("already_yours")));
    assert_eq!(again["taken"], won["taken"]);

    let (code, refused) = run_as(
        &desk,
        Some(&studio),
        &["review", "release", "--review", "1"],
    );
    assert_eq!(
        (code, &refused["error"]["code"]),
        (1, &json!("taken_elsewhere"))
    );

    let (_, work) = run_as(&desk, Some(&studio), &["work", "list"]);
    assert_eq!(work["work"][0]["taken"]["mac_name"], "Laptop");

    for outcome in ["released", "not_taken"] {
        let (code, done) = run_as(
            &desk,
            Some(&laptop),
            &["review", "release", "--review", "1"],
        );
        assert_eq!((code, &done["outcome"]), (0, &json!(outcome)));
    }
}

#[test]
fn a_mac_that_was_never_joined_takes_with_its_own_session() {
    let desk = Desk::new();
    let one = [TAKE, &["--session", "s-1"]].concat();
    let two = [TAKE, &["--session", "s-2"]].concat();
    assert_eq!(run_as(&desk, None, &one).1["outcome"], "taken");
    assert_eq!(run_as(&desk, None, &one).1["outcome"], "already_yours");
    let (code, held) = run_as(&desk, None, &two);
    assert_eq!((code, &held["taken"]["same_mac"]), (1, &json!(true)));

    let (code, refused) = run_as(&desk, None, TAKE);
    assert_eq!((code, &refused["error"]["code"]), (1, &json!("no_session")));
}

#[test]
fn a_call_from_another_mac_cannot_say_who_it_is() {
    let desk = Desk::new();
    let laptop = caller("key-b", "Laptop", false, json!("s-b"));
    let made_up = [TAKE, &["--session", "made-up"]].concat();
    let (_, won) = run_as(&desk, Some(&laptop), &made_up);
    assert_eq!(won["taken"]["session"], "s-b");

    let desk = Desk::new();
    for (handed, code) in [
        (caller("key-b", "Laptop", false, Value::Null), "no_session"),
        ("{}".to_string(), "unknown_caller"),
        ("not json".to_string(), "unknown_caller"),
        (String::new(), "unknown_caller"),
        (
            r#"{"format":1,"here":false,"session":"s"}"#.to_string(),
            "unknown_caller",
        ),
        (
            r#"{"format":2,"mac":"key-b","here":false,"session":"s"}"#.to_string(),
            "unknown_caller",
        ),
    ] {
        let (exit, refused) = run_as(&desk, Some(&handed), &made_up);
        assert_eq!(
            (exit, &refused["error"]["code"]),
            (1, &json!(code)),
            "{handed}"
        );
    }
    assert!(desk
        .store()
        .list_reviews("acme/portal", 7)
        .unwrap()
        .is_empty());
}

#[test]
fn a_dispatcher_that_takes_nothing_works_as_before() {
    let desk = Desk::new();
    let review = open_review(&desk, "acme/portal", "7", "aaa1111");
    desk.run(&["review", "link", "--review", &review, "--session", "s-1"]);
    let (_, work) = run_as(&desk, None, &["work", "list"]);
    assert_eq!(work["work"][0]["kind"], "review_requested");
    assert_eq!(work["work"][0]["taken"], Value::Null);
    let moved = desk.json(&[
        "review",
        "open",
        "--repo",
        "acme/portal",
        "--pr",
        "7",
        "--head",
        "bbb2222",
    ]);
    assert_eq!(moved["action"], "head_moved");
}

/// The page's release is the developer's: neither the commands nor the tools offer it.
#[test]
fn no_command_and_no_tool_releases_what_another_mac_took() {
    let desk = Desk::new();
    let laptop = caller("key-b", "Laptop", false, json!("s-b"));
    run_as(&desk, Some(&laptop), TAKE);
    for flag in ["--force", "--taking", "--mac", "--as", "--session"] {
        let (code, refused) = run_as(
            &desk,
            None,
            &["review", "release", "--review", "1", flag, "key-b"],
        );
        assert_eq!(
            (code, &refused["error"]["code"]),
            (1, &json!("usage")),
            "{flag}"
        );
    }
    // A tool is named in `tools.rs` as a line of its own.
    let named: Vec<&str> = include_str!("../src/mcp/tools.rs")
        .lines()
        .filter_map(|line| line.trim().strip_prefix("\"review_"))
        .collect();
    assert!(
        named.iter().any(|name| name.starts_with("open")),
        "{named:?}"
    );
    for word in ["release", "take"] {
        assert!(!named.iter().any(|name| name.contains(word)), "{named:?}");
    }
}
