//! Commands and agent tools on a Mac that was joined with others -- DEV-2001.
//!
//! Which Mac has the records is said by `mac.json`, in a home folder of the test's own.

mod common;

use common::Desk;
use serde_json::{json, Value};

const TOWER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LAPTOP: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn mac_json(desk: &Desk, said: &str) {
    let folder = desk.dir().join(".millryte");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("mac.json"), said).unwrap();
}

fn records(id: &str, name: &str) -> String {
    json!({ "format": 1, "role": "records", "id": id, "name": name, "macs": [] }).to_string()
}

fn joined() -> String {
    json!({ "format": 1, "role": "joined", "id": LAPTOP, "name": "Laptop",
            "records": { "id": TOWER, "name": "Tower" }, "macs": [] })
    .to_string()
}

fn caller(mac: &str, name: &str, here: bool) -> String {
    json!({ "format": 1, "mac": mac, "mac_name": name, "here": here, "project": "bakery",
            "workspace": "9f2c1a7b", "session": "s-1", "sign_off": here, "call": null, "lost": [] })
    .to_string()
}

/// Run a command, as this caller when there is one, and say with what it ended.
fn run(desk: &Desk, caller: Option<&str>, arguments: &[&str]) -> (i32, Value) {
    let mut command = desk.command();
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

/// `macs`, read without the store's own code.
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

const LIST: &[&str] = &["work", "list"];

#[test]
fn a_joined_mac_and_one_that_cannot_tell_open_no_store() {
    for (said, code) in [
        (joined(), "joined_mac"),
        ("{".to_string(), "unknown_role"),
        (records("x", "Tower"), "unknown_role"),
    ] {
        let desk = Desk::new();
        mac_json(&desk, &said);
        for arguments in [
            LIST,
            &["db", "path"],
            &["review", "find", "--repo", "a/b", "--pr", "1"],
        ] {
            let (exit, answer) = run(&desk, None, arguments);
            assert_eq!(
                (exit, &answer["error"]["code"]),
                (78, &json!(code)),
                "{arguments:?}"
            );
        }
        assert!(!desk.db().exists(), "a store was made");
        // The object from the app is no way past it.
        assert_eq!(run(&desk, Some(&caller(TOWER, "Tower", true)), LIST).0, 78);
        assert!(!desk.db().exists());
    }
}

#[test]
fn a_copy_in_safe_mode_runs_on_a_joined_mac() {
    let desk = Desk::new();
    mac_json(&desk, &joined());
    let output = desk
        .command()
        .env("MILLRYTE_SAFE_MODE", "1")
        .args(LIST)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn any_command_notes_the_mac_that_old_rows_belong_to_and_no_later_one_changes_it() {
    let desk = Desk::new();
    assert_eq!(run(&desk, None, LIST).0, 0);
    assert!(macs(&desk).is_empty(), "never joined: nothing is noted");

    // Joined, and called without the object, as by an agent whose connection is older.
    mac_json(&desk, &records(TOWER, "Tower"));
    assert_eq!(run(&desk, None, LIST).0, 0);
    let tower = |name: &str| (TOWER.to_string(), name.to_string(), true);
    assert_eq!(macs(&desk), [tower("Tower")]);

    // A call from the laptop is noted, and is not the Mac of the old rows.
    let laptop = caller(LAPTOP, "Laptop", false);
    assert_eq!(run(&desk, Some(&laptop), LIST).0, 0);
    let laptop = |name: &str| (LAPTOP.to_string(), name.to_string(), false);
    assert_eq!(macs(&desk), [tower("Tower"), laptop("Laptop")]);

    // The records move to the laptop, and then to a third Mac.
    let third = "c".repeat(64);
    mac_json(&desk, &records(LAPTOP, "New name"));
    assert_eq!(run(&desk, None, LIST).0, 0);
    mac_json(&desk, &records(&third, "Studio"));
    assert_eq!(run(&desk, None, LIST).0, 0);
    assert_eq!(
        macs(&desk),
        [
            tower("Tower"),
            laptop("New name"),
            (third, "Studio".to_string(), false)
        ]
    );
}

#[test]
fn an_object_that_does_not_fit_mac_json_is_refused_before_the_store() {
    let desk = Desk::new();
    mac_json(&desk, &records(TOWER, "Tower"));
    for wrong in [
        caller(LAPTOP, "Laptop", true),
        caller(TOWER, "Tower", false),
    ] {
        let (exit, answer) = run(&desk, Some(&wrong), LIST);
        assert_eq!(
            (exit, &answer["error"]["code"]),
            (78, &json!("unknown_caller"))
        );
    }
    assert!(!desk.db().exists());
}

/// What a tool answered, as the agent reads it.
fn read(answer: &Value) -> Value {
    assert_eq!(answer["isError"], false, "{answer}");
    serde_json::from_str(answer["content"][0]["text"].as_str().unwrap()).unwrap()
}

/// One request to `review-desk mcp`, and the answer to it.
fn tool(desk: &Desk, caller: Option<&str>) -> Value {
    tool_with(desk, caller, "review_find", &json!({}))
}

fn tool_with(desk: &Desk, caller: Option<&str>, name: &str, arguments: &Value) -> Value {
    let asked = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                        "params": { "name": name, "arguments": arguments } });
    let mut command = desk.command();
    if let Some(caller) = caller {
        command.env("MILLRYTE_CALLER", caller);
    }
    let output = command
        .arg("mcp")
        .write_stdin(format!("{asked}\n"))
        .output()
        .unwrap();
    serde_json::from_slice::<Value>(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {output:?}"))["result"]
        .take()
}

#[test]
fn an_agent_tool_says_in_its_answer_why_it_may_not_be_used() {
    let desk = Desk::new();
    let refused = |answer: Value, why: &str| {
        assert_eq!(answer["isError"], true, "{answer}");
        let text = answer["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(why), "{text}");
        assert!(!desk.db().exists());
    };
    refused(tool(&desk, Some("{")), "who is calling could not be read");
    mac_json(&desk, &joined());
    refused(tool(&desk, None), "joined to Tower");
    mac_json(&desk, "{");
    refused(tool(&desk, None), "mac.json could not be read");

    mac_json(&desk, &records(TOWER, "Tower"));
    assert_eq!(tool(&desk, None)["isError"], false);
    assert_eq!(macs(&desk).len(), 1, "a tool call notes the Mac too");
}

#[test]
fn a_linked_session_is_on_the_callers_mac_and_nothing_else_of_the_caller_is_kept() {
    let desk = Desk::new();
    mac_json(&desk, &records(TOWER, "Tower"));
    let laptop = caller(LAPTOP, "Laptop", false);
    let (_, opened) = run(
        &desk,
        Some(&laptop),
        &[
            "review",
            "open",
            "--repo",
            "acme/portal",
            "--pr",
            "7",
            "--head",
            "aaa1111",
        ],
    );
    let id = opened["review"]["id"].to_string();
    // The dispatcher is in its own workspace, `9f2c1a7b`, and links the session it started.
    let worker = "c0ffee00-0000-4000-8000-000000000001";
    let link = ["review", "link", "--review", &id, "--session", worker];
    assert_eq!(run(&desk, Some(&laptop), &link).0, 0);

    let on = |caller: Option<&str>| {
        let work = run(&desk, caller, LIST).1["work"][0].clone();
        assert_eq!(work["session_id"], worker);
        let shown = run(&desk, caller, &["review", "show", "--review", &id]).1;
        assert_eq!(shown["session_on"], work["session_on"]);
        // The tools say it wherever they give the session's id.
        let one = json!({ "repo": "acme/portal", "pr": 7 });
        let summary = read(&tool_with(
            &desk,
            caller,
            "review_read",
            &json!({ "review": opened["review"]["id"] }),
        ));
        let summary = &summary["summary"];
        for said in [
            &read(&tool(&desk, caller))["work"][0],
            &read(&tool_with(&desk, caller, "review_find", &one))["reviews"][0],
            summary,
            &summary["work"][0],
        ] {
            assert_eq!(said["session_on"], work["session_on"], "{said}");
        }
        work["session_on"].clone()
    };
    assert_eq!(
        on(Some(&laptop)),
        json!({ "mac_name": "Laptop", "same_mac": true })
    );
    assert_eq!(on(None), json!({ "mac_name": "Laptop", "same_mac": false }));

    // **A command that somebody else runs, in whatever folder, ties the review to nobody.**
    let visitor = caller(TOWER, "Tower", true);
    let ledger = ["review", "link", "--review", &id, "--ledger", "l-1"];
    assert_eq!(run(&desk, Some(&visitor), &ledger).0, 0);
    assert_eq!(
        run(&desk, Some(&visitor), &["message", "list", "--review", &id]).0,
        0
    );
    assert_eq!(on(None)["mac_name"], "Laptop");

    let store = std::fs::read(desk.db()).unwrap();
    let has = |text: &str| {
        store
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    };
    assert!(
        has(worker) && !has("9f2c1a7b"),
        "the dispatcher's workspace was kept"
    );
}

#[test]
fn without_mac_json_nothing_says_where_a_session_is() {
    let desk = Desk::new();
    let open = [
        "review",
        "open",
        "--repo",
        "acme/portal",
        "--pr",
        "7",
        "--head",
        "aaa1111",
        "--session",
        "s-1",
    ];
    assert_eq!(run(&desk, None, &open).0, 0);
    let work = run(&desk, None, LIST).1["work"][0].clone();
    assert_eq!(work["session_id"], "s-1");
    assert!(work.get("session_on").is_none(), "{work}");
    let kept: Option<String> = rusqlite::Connection::open(desk.db())
        .unwrap()
        .query_row("SELECT session_mac FROM reviews", [], |row| row.get(0))
        .unwrap();
    assert_eq!(kept, None);
}

#[test]
fn the_agent_is_told_that_a_message_is_no_approval() {
    let desk = Desk::new();
    let store = desk.store();
    let id = store
        .open_review("acme/portal", 7, "aaa1111")
        .unwrap()
        .review
        .id;
    let from =
        review_desk_store::Caller::of_this_request(Some(&caller(LAPTOP, "Laptop", false)), None)
            .unwrap();
    store.note_mac(&from).unwrap();
    let step = review_desk_store::ReviewLayerName::Draft;
    store
        .ask_session_from(id, step, None, "Yes, post it.", &from)
        .unwrap();
    let id = id.to_string();
    let list = ["message", "list", "--review", &id];
    let message = run(&desk, None, &list).1["messages"][0].clone();
    assert_eq!(
        (&message["approval"], &message["mac_name"]),
        (&json!(false), &json!("Laptop"))
    );
    let plain = desk.command().args(list).output().unwrap().stdout;
    let plain = String::from_utf8(plain).unwrap();
    assert!(
        plain.contains("(from Laptop, no approval): Yes, post it."),
        "{plain}"
    );
    let summary = read(&tool_with(
        &desk,
        None,
        "review_read",
        &json!({ "review": 1 }),
    ));
    let unread = &summary["summary"]["unread_messages"][0];
    assert_eq!(
        (&unread["approval"], &unread["mac_name"]),
        (&json!(false), &json!("Laptop")),
        "{summary}"
    );
}
