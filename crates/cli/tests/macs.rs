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

/// One request to `review-desk mcp`, and the answer to it.
fn tool(desk: &Desk, caller: Option<&str>) -> Value {
    let asked = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                        "params": { "name": "review_find", "arguments": {} } });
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
