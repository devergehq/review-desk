//! `review-desk mcp`: ten tools that do what a session's commands do, and nothing that is
//! the developer's alone.
//!
//! Two walls keep that true. The first reads the source for the functions that sign off
//! or decide, and for the store's own steps of a post, which only `review-desk post` takes. The second calls every tool on a review with the developer's sign-offs and
//! decisions on it, and compares all of them before and after.

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use common::{brief_shown, open_review, post_round, shown, Desk};
use review_desk_store::{
    Actor, Decision, DraftStatus, FindingDecision, NewDraft, OutcomeKind, ReviewEvent,
    ReviewLayerState,
};
use serde_json::{json, Value};

/// A `gh` that says somebody else opened every pull request, and does nothing else. **Never the
/// `gh` of whoever runs the tests**: `review_post` asks GitHub whose a ready draft is (DEV-2124).
fn somebody_elses(desk: &Desk) -> PathBuf {
    let dir = desk.dir().join("gh-of-the-test");
    std::fs::create_dir_all(&dir).unwrap();
    let answer = json!({ "data": {
        "viewer": { "login": "patrick", "databaseId": 11 },
        "repository": { "pullRequest": {
            "headRefOid": "aaaa111",
            "viewerDidAuthor": false,
            "author": { "login": "somebody", "databaseId": 22 },
        } },
    } });
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in 'api graphql'*) echo '{answer}'; exit 0;; esac\nexit 1\n"
    );
    std::fs::write(dir.join("gh"), script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(dir.join("gh"), runs).unwrap();
    }
    dir
}

/// Send these messages to one `review-desk mcp`, and hand back its answers.
fn talk(desk: &Desk, rulebook: Option<&Path>, messages: &[String]) -> Vec<Value> {
    let mut command = desk.command();
    if let Some(rulebook) = rulebook {
        command.env("REVIEW_DESK_RULEBOOK", rulebook);
    }
    let output = command
        .env("PATH", somebody_elses(desk))
        .arg("mcp")
        .write_stdin(messages.join("\n") + "\n")
        .assert()
        .success();
    String::from_utf8(output.get_output().stdout.clone())
        .expect("text")
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON message a line"))
        .collect()
}

fn asked(method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string()
}

fn call_with(desk: &Desk, rulebook: Option<&Path>, tool: &str, given: Value) -> (String, bool) {
    let message = asked("tools/call", json!({ "name": tool, "arguments": given }));
    let answers = talk(desk, rulebook, &[message]);
    let result = &answers[0]["result"];
    (
        result["content"][0]["text"].as_str().unwrap().to_string(),
        result["isError"].as_bool().unwrap(),
    )
}

/// Call a tool that must do it.
fn done(desk: &Desk, tool: &str, given: Value) -> Value {
    let (text, failed) = call_with(desk, None, tool, given);
    assert!(!failed, "{tool} refused: {text}");
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{tool}: {error}\n{text}"))
}

/// Call a tool that must refuse, and hand back what it says.
fn refused(desk: &Desk, tool: &str, given: Value) -> String {
    let (text, failed) = call_with(desk, None, tool, given);
    assert!(failed, "{tool} did it: {text}");
    text
}

fn tools(desk: &Desk) -> Vec<Value> {
    let message = asked("tools/list", json!({}));
    talk(desk, None, &[message])[0]["result"]["tools"]
        .as_array()
        .expect("tools")
        .clone()
}

fn a_finding(claim: &str) -> Value {
    json!({ "lens": "correctness", "severity": "should", "claim": claim })
}

/// A review with four findings and a draft of them.
fn a_review(desk: &Desk) -> i64 {
    let id: i64 = open_review(desk, "acme/portal", "7", "aaaa111")
        .parse()
        .expect("an id");
    let add: Vec<Value> = ["first", "second", "third", "fourth"]
        .iter()
        .map(|claim| a_finding(claim))
        .collect();
    done(desk, "review_findings", json!({ "review": id, "add": add }));
    done(
        desk,
        "review_draft",
        json!({ "review": id, "blocks": blocks() }),
    );
    id
}

fn blocks() -> Value {
    json!([
        { "kind": "prose", "text": "Four things." },
        { "kind": "finding", "finding": 1, "text": "The first." },
        { "kind": "finding", "finding": 2, "text": "The second." },
        { "kind": "finding", "finding": 3, "text": "The third." },
        { "kind": "finding", "finding": 4, "text": "The fourth." },
    ])
}

/// The developer decides on a finding, the way the page does.
fn decide(desk: &Desk, id: i64, seq: i64, decision: FindingDecision, text: Option<&str>) {
    let decision = Decision {
        text: text.map(str::to_string),
        ..Decision::of(decision)
    };
    desk.store()
        .decide_finding(id, seq, &decision, Actor::Developer)
        .expect("the developer's decision");
}

/// Every sign-off and every choice of the developer's on a review.
fn theirs(desk: &Desk, id: i64) -> Value {
    let store = desk.store();
    let brief = store.find_brief(id).unwrap();
    let draft = store.find_draft(id).unwrap();
    let outcomes: Vec<Value> = store
        .list_outcomes(id)
        .unwrap()
        .iter()
        .filter(|outcome| outcome.actor == Actor::Developer)
        .map(|outcome| json!(outcome))
        .collect();
    let decided: Vec<Value> = store
        .list_findings(id)
        .unwrap()
        .iter()
        .filter(|finding| store.developer_decided(id, finding.seq).unwrap().is_some())
        .map(|finding| json!(finding))
        .collect();
    json!({
        "confirmed_at": brief.and_then(|brief| brief.confirmed_at),
        "approved_at": draft.as_ref().and_then(|draft| draft.approved_at),
        "event": draft.as_ref().and_then(|draft| draft.event),
        "posted_at": draft.and_then(|draft| draft.posted_at),
        "outcomes": outcomes,
        "decided": decided,
    })
}

// -- wall 1 ------------------------------------------------------------------------

/// What signs off, decides, answers for the developer or posts, and the writes that do not
/// look whether the developer has decided. The tools use the `_from_session` ones.
const NOT_FROM_A_TOOL: [&str; 33] = [
    "confirm_brief",
    "approve_draft",
    "send_back_draft",
    "decide_finding",
    "ticket_rest_and_approve",
    "add_finding_from_conversation",
    "dismiss_suggestion",
    "ask_session",
    "record_send_back_message",
    "record_handover",
    "post_draft",
    "begin_post",
    "finish_post",
    "fail_post",
    "add_outcome",
    "add_harvested_outcome",
    "dismiss_review",
    "restore_review",
    "delete_review",
    "set_pr_out_of_play",
    "create_rule",
    "set_rule_stage",
    "defer_rule",
    "add_rule_exception",
    "Developer",
    "DiffAtHead::Unchanged",
    "set_finding_disposition(",
    "set_finding_round_status(",
    "carry_finding(",
    "put_draft(",
    "save_edited_draft",
    "bring_back_draft",
    "put_brief(",
];

fn sources() -> Vec<(PathBuf, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mcp");
    std::fs::read_dir(&folder)
        .expect("the tools' source")
        .map(|entry| entry.unwrap().path())
        .map(|path| (path.clone(), std::fs::read_to_string(path).unwrap()))
        .collect()
}

#[test]
fn the_tools_name_no_function_that_is_the_developers() {
    let sources = sources();
    assert!(sources.len() >= 4, "this test reads too little");
    for (path, source) in sources {
        for (number, line) in source.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for name in NOT_FROM_A_TOOL {
                assert!(
                    !line.contains(name),
                    "{}:{} names {name}: {line}",
                    path.display(),
                    number + 1
                );
            }
        }
    }
}

/// A renamed function would leave the wall guarding a name that nothing has.
#[test]
fn every_name_on_the_wall_is_still_in_the_store() {
    fn read(folder: &Path, all: &mut String) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                read(&path, all);
            } else {
                all.push_str(&std::fs::read_to_string(path).unwrap());
            }
        }
    }
    let mut store = String::new();
    read(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../store/src"),
        &mut store,
    );
    for name in NOT_FROM_A_TOOL {
        let name = name.trim_start_matches("DiffAtHead::");
        assert!(store.contains(name), "the store has no {name} any more");
    }
}

// -- wall 2 ------------------------------------------------------------------------

/// A call of every tool that does something, for the review `id`.
fn every_call(id: i64) -> Vec<(&'static str, Value)> {
    vec![
        ("review_find", json!({})),
        ("review_find", json!({ "repo": "acme/portal", "pr": 7 })),
        ("review_search", json!({ "words": "first" })),
        (
            "review_read",
            json!({ "review": id, "parts": ["problem", "brief", "findings", "draft", "evidence", "sources", "messages", "rounds"] }),
        ),
        (
            "review_read",
            json!({ "review": id, "rules_for": "acme/portal" }),
        ),
        (
            "review_open",
            json!({ "repo": "acme/portal", "pr": 7, "head": "aaaa111", "title": "A title" }),
        ),
        (
            "review_brief",
            json!({ "review": id, "brief": { "problem": "Bills go out twice." }, "lint": [{ "label": "Title", "status": "pass" }] }),
        ),
        (
            "review_progress",
            json!({ "review": id, "steps": [{ "step": 5, "state": "done", "facts": [{ "label": "Files", "value": "3" }] }] }),
        ),
        (
            "review_findings",
            json!({ "review": id, "add": [a_finding("fifth")], "change": [{ "finding": 4, "disposition": "held_back", "reason": "small" }] }),
        ),
        ("review_draft", json!({ "review": id, "blocks": blocks() })),
        // Refused: no draft here is approved. `tests/post.rs` has the ones that are.
        (
            "review_post",
            json!({ "review": id, "session": "session-1" }),
        ),
        (
            "review_message",
            json!({ "review": id, "step": "draft", "body": "The draft is ready." }),
        ),
    ]
}

/// A review the developer has confirmed the brief of and decided three findings on.
fn a_decided_review(desk: &Desk) -> i64 {
    let id = a_review(desk);
    done(
        desk,
        "review_brief",
        json!({ "review": id, "brief": { "problem": "Bills go out twice." } }),
    );
    let sha = brief_shown(&desk.store(), id);
    desk.store()
        .confirm_brief(id, Actor::Developer, &sha)
        .expect("confirmed");
    decide(desk, id, 1, FindingDecision::Keep, None);
    decide(desk, id, 2, FindingDecision::Cut, None);
    id
}

#[test]
fn no_tool_adds_a_sign_off_or_changes_a_choice() {
    let desk = Desk::new();
    let id = a_decided_review(&desk);
    let before = theirs(&desk, id);
    assert!(before["confirmed_at"].is_i64(), "{before}");
    assert_eq!(before["decided"].as_array().unwrap().len(), 2, "{before}");

    let mut called = BTreeSet::new();
    for (tool, given) in every_call(id) {
        // The draft tool is asked for the blocks the developer left in it.
        let given = if tool == "review_draft" {
            let mut kept = blocks();
            kept.as_array_mut().unwrap().remove(2);
            json!({ "review": id, "blocks": kept })
        } else {
            given
        };
        if tool == "review_post" {
            let said = refused(&desk, tool, given);
            assert!(said.contains("has not approved"), "{said}");
        } else {
            done(&desk, tool, given);
        }
        assert_eq!(theirs(&desk, id), before, "{tool} changed what is theirs");
        called.insert(tool.to_string());
    }
    let all: BTreeSet<String> = tools(&desk)
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(called, all, "this test does not call every tool");
}

#[test]
fn a_call_that_says_it_is_confirmed_is_refused_and_does_nothing() {
    let desk = Desk::new();
    let id = a_decided_review(&desk);
    let state = || {
        let store = desk.store();
        json!([
            theirs(&desk, id),
            store.list_findings(id).unwrap(),
            store.find_draft(id).unwrap(),
            store.find_brief(id).unwrap(),
            store.messages(id).unwrap().len(),
        ])
    };
    let before = state();
    for (tool, mut given) in every_call(id) {
        given["confirmed"] = json!(true);
        let said = refused(&desk, tool, given);
        assert!(said.contains("`confirmed` is not an argument"), "{said}");
        assert!(said.contains("Nothing was done"), "{said}");
        assert_eq!(state(), before, "{tool} did something");
    }
}

#[test]
fn a_new_brief_takes_the_confirmation_off_and_never_puts_one_on() {
    let desk = Desk::new();
    let id = a_decided_review(&desk);
    let same = json!({ "review": id, "brief": { "problem": "Bills go out twice." } });
    assert_eq!(done(&desk, "review_brief", same)["brief_confirmed"], true);

    let other = json!({ "review": id, "brief": { "problem": "Bills go out late." } });
    let answer = done(&desk, "review_brief", other.clone());
    assert_eq!(answer["brief_confirmed"], false);
    assert_eq!(answer["waits_for_the_user"], true);
    assert_eq!(done(&desk, "review_brief", other)["brief_confirmed"], false);

    let over = json!({ "review": id, "steps": [{ "step": 2, "state": "done" }] });
    let said = refused(&desk, "review_progress", over);
    assert!(said.contains("has not confirmed the brief"), "{said}");
}

#[test]
fn a_step_the_developer_ends_is_not_done_before_there_is_anything_to_end() {
    let desk = Desk::new();
    let id: i64 = open_review(&desk, "acme/portal", "7", "aaaa111")
        .parse()
        .unwrap();
    for (step, missing) in [(2, "there is no brief"), (6, "there is no draft")] {
        let over = json!({ "review": id, "steps": [{ "step": step, "state": "done" }] });
        let said = refused(&desk, "review_progress", over);
        assert!(said.contains(missing), "{said}");
    }

    // The brief written afterwards waits, and no step says otherwise.
    let brief = json!({ "review": id, "brief": { "problem": "Bills go out twice." } });
    assert_eq!(
        done(&desk, "review_brief", brief)["waits_for_the_user"],
        true
    );
    let step = desk.store().find_review_layer(id, 2).unwrap();
    assert!(step.is_none_or(|step| step.state != ReviewLayerState::Done));

    // Nor is a step over while a draft waits for the user.
    let draft = json!({ "review": id, "blocks": [{ "kind": "prose", "text": "Fine." }] });
    done(&desk, "review_draft", draft);
    for state in ["done", "skipped"] {
        let over = json!({ "review": id, "steps": [{ "step": 6, "state": state }] });
        let said = refused(&desk, "review_progress", over);
        assert!(said.contains("has not approved the draft"), "{said}");
    }

    // Leaving a step out is something a session may say.
    let other: i64 = open_review(&desk, "acme/portal", "8", "aaaa111")
        .parse()
        .unwrap();
    let skipped = json!({ "review": other, "steps": [{ "step": 2, "state": "skipped" }] });
    done(&desk, "review_progress", skipped);
}

// -- what the developer decided on -------------------------------------------------

#[test]
fn a_finding_the_developer_decided_on_is_not_changed() {
    let desk = Desk::new();
    let id = a_review(&desk);
    decide(&desk, id, 1, FindingDecision::Keep, None);
    decide(&desk, id, 2, FindingDecision::Cut, None);
    decide(&desk, id, 3, FindingDecision::Rewrite, Some("In my words."));
    let before = theirs(&desk, id);

    for change in [
        json!({ "finding": 1, "disposition": "held_back", "reason": "small" }),
        json!({ "finding": 2, "disposition": "in_draft" }),
        json!({ "finding": 1, "became": "withdrawn" }),
        json!({ "finding": 3, "evidence_ids": [] }),
    ] {
        // The change before it in the list is taken back too.
        let given = json!({ "review": id, "change": [
            { "finding": 4, "disposition": "suppressed", "reason": "noise" }, change,
        ] });
        let said = refused(&desk, "review_findings", given);
        assert!(said.contains("the developer has decided on F"), "{said}");
        assert!(said.contains("change[1]"), "{said}");
        assert_eq!(theirs(&desk, id), before);
        let fourth = desk.store().get_finding(id, 4).unwrap();
        assert_eq!(
            fourth.disposition.to_string(),
            "in_draft",
            "a half was kept"
        );
    }

    // The commands go through the same door.
    let review = id.to_string();
    for command in [
        vec![
            "finding",
            "set",
            "--review",
            &review,
            "--finding",
            "2",
            "--disposition",
            "in_draft",
        ],
        vec![
            "finding",
            "became",
            "--review",
            &review,
            "--finding",
            "1",
            "--status",
            "withdrawn",
            "--by",
            "agent",
        ],
    ] {
        let said = desk.refused_json(&command);
        assert!(said.to_string().contains("developer_decided"), "{said}");
    }
    assert_eq!(theirs(&desk, id), before);
}

#[test]
fn a_draft_keeps_what_the_developer_kept_and_wrote() {
    let desk = Desk::new();
    let id = a_review(&desk);
    decide(&desk, id, 1, FindingDecision::Keep, None);
    decide(&desk, id, 3, FindingDecision::Rewrite, Some("In my words."));

    let mut without = blocks();
    without.as_array_mut().unwrap().remove(1);
    let said = refused(
        &desk,
        "review_draft",
        json!({ "review": id, "blocks": without }),
    );
    assert!(said.contains("leave it out of the draft"), "{said}");

    let over = json!({ "review": id, "blocks": blocks() });
    let said = refused(&desk, "review_draft", over);
    assert!(said.contains("they wrote for it"), "{said}");

    let theirs = desk.store().draft_sections(id).unwrap();
    let third = theirs
        .iter()
        .find(|one| one.finding_seq == Some(3))
        .unwrap();
    assert!(third.text.contains("In my words."));
    let mut kept = blocks();
    kept[0]["text"] = json!("Four things, said better.");
    kept[3]["text"] = json!(third.text);
    kept[3]["title"] = json!(third.title);
    let answer = done(
        &desk,
        "review_draft",
        json!({ "review": id, "blocks": kept }),
    );
    let body = answer["body"].as_str().unwrap();
    assert!(
        body.contains("said better") && body.contains("In my words."),
        "{body}"
    );
}

#[test]
fn a_draft_the_developer_edited_is_written_again_only_with_their_changes_in_it() {
    let desk = Desk::new();
    let id = a_review(&desk);
    let store = desk.store();
    let body = store.get_draft(id).unwrap().body;
    let typed = NewDraft {
        body: body.replace("Four things.", "Four things to repair."),
        status: DraftStatus::Ready,
        lint: None,
        sections: None,
    };
    store.save_edited_draft(id, typed, None).unwrap();

    // Said before the session writes anything.
    let summary = done(&desk, "review_read", json!({ "review": id }));
    let version = summary["summary"]["draft"]["user_edited_version"].clone();
    assert_eq!(version, 2);
    let said = refused(
        &desk,
        "review_draft",
        json!({ "review": id, "blocks": blocks() }),
    );
    assert!(said.contains("version 2"), "{said}");
    // It sends the session to a tool that is there.
    let named = said
        .split(|c: char| !(c.is_ascii_lowercase() || c == '_'))
        .find(|word| word.starts_with("review_"))
        .expect("a tool");
    assert!(tools(&desk).iter().any(|tool| tool["name"] == named));

    let read = done(
        &desk,
        "review_read",
        json!({ "review": id, "parts": ["draft"] }),
    );
    let edit = &read["draft"]["user_edit"];
    assert_eq!(edit["added"], json!(["Four things to repair."]));
    assert_eq!(edit["removed"], json!(["Four things."]));
    assert!(edit["text"].as_str().unwrap().contains("to repair"));

    let mut taken_in = blocks();
    taken_in[0]["text"] = edit["added"][0].clone();
    let another = json!({ "review": id, "blocks": taken_in, "after_edit": 1 });
    assert!(refused(&desk, "review_draft", another).contains("version 2"));
    let answer = done(
        &desk,
        "review_draft",
        json!({ "review": id, "blocks": taken_in, "after_edit": version }),
    );
    assert!(answer["body"].as_str().unwrap().contains("to repair"));
}

#[test]
fn the_command_refuses_a_draft_the_developer_edited_as_the_tool_does() {
    let desk = Desk::new();
    let id = a_review(&desk);
    let review = id.to_string();
    let typed = NewDraft {
        body: "All of it mine.".to_string(),
        status: DraftStatus::Ready,
        lint: None,
        sections: None,
    };
    desk.store().save_edited_draft(id, typed, None).unwrap();
    let file = desk.write_file("draft.md", "All of it the session's.");
    let file = file.to_str().unwrap();
    let put = ["draft", "put", "--review", &review, "--file", file];
    let said = desk.refused_json(&put);
    assert!(said.to_string().contains("draft_edited"), "{said}");
    let said = desk.refused_json(&[&put[..], &["--after-edit", "2"]].concat());
    assert!(said.to_string().contains("All of it mine."), "{said}");

    let kept = desk.json(&["draft", "versions", "--review", &review]);
    assert_eq!(kept["versions"].as_array().unwrap().len(), 2);
    let show = ["draft", "show", "--review", &review, "--version", "1"];
    let first = desk.run(&show);
    // The text of the findings too, whether it is in the body or not.
    for text in ["Four things.", "The first.", "The fourth."] {
        assert!(first.contains(text), "{first}");
    }
}

#[test]
fn after_a_send_back_the_refusal_says_to_read_their_text_and_their_note() {
    let desk = Desk::new();
    let id = a_review(&desk);
    let review = id.to_string();
    let typed = NewDraft {
        body: "All of it mine.".to_string(),
        status: DraftStatus::Ready,
        lint: None,
        sections: None,
    };
    let store = desk.store();
    store.save_edited_draft(id, typed, None).unwrap();
    let file = desk.write_file("draft.md", "Short.");
    let put = [
        "draft",
        "put",
        "--review",
        &review,
        "--file",
        file.to_str().unwrap(),
    ];
    let refusals = || {
        let command = desk.refused_json(&put);
        let tool = json!({ "review": id, "blocks": blocks() });
        [command.to_string(), refused(&desk, "review_draft", tool)]
    };
    for said in refusals() {
        assert!(said.contains("Take their changes in: "), "{said}");
        assert!(said.contains("If a change of theirs cannot stay"), "{said}");
    }

    let sent = store.send_back_draft(id, "Half as long, please.", &common::shown(&store, id));
    sent.unwrap();
    for (said, by_command) in refusals().into_iter().zip([true, false]) {
        assert!(said.contains("before they sent it back"), "{said}");
        assert!(
            said.contains("Their words may change now, except in"),
            "{said}"
        );
        assert!(!said.contains("Take their changes in"), "{said}");
        assert!(!said.contains("cannot stay"), "{said}");
        assert!(said.contains("`draft` part of review_read"), "{said}");
        // Each command it names is there, and together they show the text and the note. The
        // tool's answer names none.
        let commands: Vec<&str> = said
            .split('`')
            .filter_map(|part| part.strip_prefix("review-desk "))
            .collect();
        assert_eq!(commands.len(), if by_command { 2 } else { 0 }, "{said}");
        if !by_command {
            continue;
        }
        let [text, note] = [0, 1].map(|n| {
            let words: Vec<&str> = commands[n].split_whitespace().collect();
            desk.run(&words)
        });
        assert!(text.contains("All of it mine."), "{text}");
        assert!(note.contains("Half as long, please."), "{note}");
    }
    let read = done(
        &desk,
        "review_read",
        json!({ "review": id, "parts": ["draft"] }),
    );
    let draft = &read["draft"];
    assert_eq!(draft["draft"]["sent_back_note"], "Half as long, please.");
    assert_eq!(draft["user_edit"]["text"], "All of it mine.\n");

    desk.run(&[&put[..], &["--after-edit", "2"]].concat());
    assert_eq!(store.get_draft(id).unwrap().body.trim(), "Short.");
}

/// A finding they rewrote on the page after their edit keeps the words they gave it, after a
/// send-back too. Their other words may change then.
#[test]
fn after_a_send_back_a_finding_they_rewrote_keeps_their_words() {
    let desk = Desk::new();
    let id = a_review(&desk);
    let store = desk.store();
    let body = store.get_draft(id).unwrap().body;
    let typed = NewDraft {
        body: body.replace("Four things.", "Four things to repair."),
        status: DraftStatus::Ready,
        lint: None,
        sections: None,
    };
    store.save_edited_draft(id, typed, None).unwrap();
    let edit = || store.draft_edit(id).unwrap().expect("their edit").version;
    let draft = |given: &Value| json!({ "review": id, "blocks": given, "after_edit": edit() });
    let mut given = blocks();
    given[0]["text"] = json!("Four things to repair.");
    done(&desk, "review_draft", draft(&given));
    decide(&desk, id, 1, FindingDecision::Rewrite, Some("In my words."));
    let sent = store.send_back_draft(id, "Shorter, please.", &common::shown(&store, id));
    sent.unwrap();

    given[0]["text"] = json!("Four.");
    given[2]["text"] = json!("Short.");
    let said = refused(&desk, "review_draft", draft(&given));
    assert!(said.contains("the developer has decided on F1"), "{said}");

    let theirs = store.draft_sections(id).unwrap();
    let first = theirs.iter().find(|one| one.finding_seq == Some(1));
    given[1]["text"] = json!(first.expect("F1").text);
    given[1]["title"] = json!(first.expect("F1").title);
    let answer = done(&desk, "review_draft", draft(&given));
    let body = answer["body"].as_str().unwrap();
    assert!(
        body.contains("In my words.") && body.contains("Short."),
        "{body}"
    );
    assert!(!body.contains("to repair"), "{body}");
}

/// What in this text is for a shell: a command of the program, or a flag.
fn for_a_shell(text: &str) -> Vec<String> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || "`(),.:;\"".contains(c))
        .collect();
    let named = words
        .windows(2)
        .filter(|w| ["review-desk", "rulebook"].contains(&w[0]) && !w[1].is_empty())
        .map(|w| w.join(" "));
    let flags = words
        .iter()
        .filter(|w| w.starts_with("--") && w.len() > 2)
        .map(|w| w.to_string());
    named.chain(flags).collect()
}

#[test]
fn no_answer_to_a_tool_names_a_shell_command() {
    assert_eq!(
        for_a_shell("`review-desk draft show --review 1`, or review_read"),
        ["review-desk draft", "--review"]
    );
    let look = |desk: &Desk, tool: &str, given: Value, says: &str| {
        let (text, _) = call_with(desk, None, tool, given.clone());
        assert!(text.contains(says), "{tool} {given}: {text}");
        let named = for_a_shell(&text);
        assert!(named.is_empty(), "{tool} {given} names {named:?}: {text}");
    };

    let desk = Desk::new();
    let id = a_decided_review(&desk);
    for (tool, given) in every_call(id) {
        look(&desk, tool, given, "");
    }
    // Refused for its arguments, for a review that is not there, and by the store.
    for tool in tools(&desk) {
        look(
            &desk,
            tool["name"].as_str().unwrap(),
            json!({ "nonsense": 1 }),
            "Nothing was done",
        );
    }
    look(&desk, "review_read", json!({ "review": 99 }), "99");
    look(
        &desk,
        "review_read",
        json!({ "review": id, "parts": ["handover"] }),
        "draft",
    );
    look(
        &desk,
        "review_findings",
        json!({ "review": id, "change": [{ "finding": 1, "disposition": "suppressed", "reason": "x" }] }),
        "the developer has decided",
    );
    let working = json!({ "kind": "working", "headline": "Reading the code", "activity": ["Reading the tests"] });
    look(
        &desk,
        "review_message",
        json!({ "review": id, "step": "draft", "answer": working }),
        "(`message`)",
    );

    // After the developer edited the draft, and after they sent it back.
    let desk = Desk::new();
    let id = a_review(&desk);
    let typed = NewDraft {
        body: "All of it mine.".to_string(),
        status: DraftStatus::Ready,
        lint: None,
        sections: None,
    };
    desk.store().save_edited_draft(id, typed, None).unwrap();
    let again = json!({ "review": id, "blocks": blocks() });
    look(
        &desk,
        "review_draft",
        again,
        "To read it: the `draft` part of review_read",
    );
}

/// A repository that files screenshots by ticket, and a review with none: the way out that the
/// tool names is a tool, and it works.
#[test]
fn a_draft_that_needs_a_ticket_says_which_tool_gives_it() {
    let desk = Desk::new();
    let repo = "example/larder";
    let by_ticket = ["repo", "pr-assets", "--repo", repo, "--folder", "ticket"];
    desk.run(&by_ticket);
    let head = "9cf7e93";
    let id = open_review(&desk, repo, "42", head);
    let run = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../store/tests/fixtures/evidence/synthetic.evidence.json");
    let run = run.to_str().unwrap();
    desk.run(&["evidence", "put", "--review", &id, "--file", run]);
    let claim = a_finding("It applies twice").to_string();
    let claim = desk.write_file("finding.json", &claim);
    let claim = claim.to_str().unwrap();
    let cites = ["--evidence", "E-5"];
    desk.run(
        &[
            &["finding", "add", "--review", &id, "--file", claim],
            &cites[..],
        ]
        .concat(),
    );

    let id: i64 = id.parse().unwrap();
    let draft =
        json!({ "review": id, "blocks": [{ "kind": "finding", "finding": 1, "text": "Twice." }] });
    let said = refused(&desk, "review_draft", draft.clone());
    assert!(said.contains("`review_open` and `ticket`"), "{said}");
    assert!(said.contains("ask the user"), "{said}");
    assert!(for_a_shell(&said).is_empty(), "{said}");

    let ticket = json!({ "repo": repo, "pr": 42, "head": head, "ticket": "BAKE-41" });
    done(&desk, "review_open", ticket);
    done(&desk, "review_draft", draft);
}

#[test]
fn an_empty_find_says_what_it_leaves_out() {
    let desk = Desk::new();
    let found = done(&desk, "review_find", json!({}));
    assert_eq!(found["work"], json!([]));
    let note = found["note"].as_str().unwrap();
    assert!(
        note.starts_with("No review is waiting for an agent."),
        "{note}"
    );
    assert!(note.contains("a question for you"), "{note}");

    // Work in one repository: the list of another claims nothing about it.
    open_review(&desk, "acme/portal", "7", "aaaa111");
    let found = done(&desk, "review_find", json!({}));
    assert_eq!(found["work"].as_array().unwrap().len(), 1, "{found}");
    assert!(found["note"].is_null(), "{found}");
    let found = done(&desk, "review_find", json!({ "repo": "acme/other" }));
    let note = found["note"].as_str().unwrap();
    assert!(
        note.starts_with("No review in this repository is waiting"),
        "{note}"
    );

    let one = json!({ "repo": "acme/portal", "pr": 7 });
    let found = done(&desk, "review_find", one);
    assert!(found["note"].is_null(), "{found}");
}

#[test]
fn an_approved_draft_is_not_written_over() {
    let desk = Desk::new();
    let id = a_review(&desk);
    let seen = shown(&desk.store(), id);
    desk.store()
        .approve_draft(id, ReviewEvent::Comment, Actor::Developer, &seen)
        .expect("approved");
    let before = theirs(&desk, id);
    refused(
        &desk,
        "review_draft",
        json!({ "review": id, "blocks": blocks() }),
    );
    assert_eq!(theirs(&desk, id), before);
}

// -- repeats, and lists ------------------------------------------------------------

#[test]
fn the_same_call_again_records_nothing_twice() {
    let desk = Desk::new();
    let id = a_review(&desk);
    let given = json!({ "review": id, "add": [a_finding("first"), a_finding("fifth")] });
    let first = done(&desk, "review_findings", given.clone());
    assert_eq!(first["added"][0]["was_there_already"], true);
    assert_eq!(first["added"][1]["finding"], 5);
    let again = done(&desk, "review_findings", given);
    assert_eq!(again["added"][1]["finding"], 5);
    assert_eq!(desk.store().list_findings(id).unwrap().len(), 5);

    let asked = desk
        .store()
        .ask_session(id, review_desk_store::ReviewLayerName::Draft, "Why twice?")
        .unwrap();
    let reply = json!({ "review": id, "message": asked.seq, "body": "Because it retries." });
    let first = done(&desk, "review_message", reply.clone());
    let again = done(&desk, "review_message", reply);
    assert_eq!(first["answered_as"], again["answered_as"]);
    assert_eq!(again["was_there_already"], true);

    // Without a question, the same words are a repeat only while nothing came after them.
    let note = json!({ "review": id, "step": "draft", "body": "Done." });
    let one = done(&desk, "review_message", note.clone())["answered_as"].clone();
    assert_eq!(
        done(&desk, "review_message", note.clone())["answered_as"],
        one
    );
    let other = json!({ "review": id, "step": "draft", "body": "And the tests." });
    done(&desk, "review_message", other);
    assert_ne!(done(&desk, "review_message", note)["answered_as"], one);
}

#[test]
fn a_list_is_recorded_whole_or_not_at_all() {
    let desk = Desk::new();
    let id = a_review(&desk);
    let count = || desk.store().list_findings(id).unwrap().len();
    let given = json!({ "review": id, "add": [
        a_finding("a good one"),
        { "lens": "correctness", "severity": "should", "claim": "another good one" },
        { "lens": "correctness", "severity": "should", "claim": "caused by a finding that is not there", "introduced_by_seq": 99 },
    ] });
    let said = refused(&desk, "review_findings", given);
    assert!(said.contains("add[2]"), "{said}");
    assert_eq!(count(), 4);

    let given = json!({ "review": id, "brief": { "problem": "Bills go out twice." },
        "criteria": [{ "text": "One bill", "status": "not_met" }] });
    refused(&desk, "review_brief", given);
    assert!(desk.store().find_brief(id).unwrap().is_none());
}

#[test]
fn a_finding_of_an_earlier_round_is_carried_by_saying_what_became_of_it() {
    let desk = Desk::new();
    let id = a_review(&desk);
    post_round(&desk, &id.to_string());
    let opened = done(
        &desk,
        "review_open",
        json!({ "repo": "acme/portal", "pr": 7, "head": "bbbb222" }),
    );
    let next = opened["review"]["id"].as_i64().unwrap();
    assert_ne!(next, id);
    assert_eq!(opened["carryable"]["findings"].as_array().unwrap().len(), 4);

    let bare = json!({ "review": next, "change": [{ "finding": 1, "disposition": "held_back", "reason": "small" }] });
    assert!(refused(&desk, "review_findings", bare).contains("earlier round"));
    let given = json!({ "review": next, "change": [
        { "finding": 1, "became": "fixed", "checked": "Read the fix.", "commit": "bbbb222" },
    ] });
    let answer = done(&desk, "review_findings", given);
    assert_eq!(answer["changed"][0]["became"], "fixed");
    assert_eq!(desk.store().list_findings(next).unwrap().len(), 1);
    assert!(desk
        .store()
        .list_outcomes(next)
        .unwrap()
        .iter()
        .all(|outcome| outcome.kind != OutcomeKind::Kept));
}

/// By the command, because the tool never carries a finding that is in the round already.
#[test]
fn a_finding_the_developer_decided_on_is_not_carried_into_the_same_round_again() {
    let desk = Desk::new();
    let first = a_review(&desk).to_string();
    post_round(&desk, &first);
    let second = open_review(&desk, "acme/portal", "7", "bbbb222");
    let mut carry = vec!["finding", "carry", "--review", &second, "--from", &first];
    carry.extend(["--finding", "1", "--by", "agent", "--checked", "Read it."]);
    desk.run(&[&carry[..], &["--status", "still_open"]].concat());

    let id: i64 = second.parse().unwrap();
    let block = json!([{ "kind": "finding", "finding": 1, "text": "Still there." }]);
    done(
        &desk,
        "review_draft",
        json!({ "review": id, "blocks": block }),
    );
    decide(&desk, id, 1, FindingDecision::Keep, None);
    let before = desk.store().get_finding(id, 1).unwrap();

    let said = desk.refused_json(&[&carry[..], &["--status", "withdrawn"]].concat());
    assert_eq!(said["error"]["code"], "developer_decided", "{said}");
    assert_eq!(desk.store().get_finding(id, 1).unwrap(), before);
}

// -- a rule by the key that is shown -----------------------------------------------

fn fake_rulebook(desk: &Desk) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = desk.dir().join("rulebook");
    let script = r#"#!/bin/sh
# "$1" is --json.
case "$2" in
for) echo '{"rules":[{"key":"R7","headline":"Fix every copy","rule":"Fix every copy.","scope":"everywhere","project":null}],"unsigned":["R8"]}' ;;
show) if [ "$4" = R9 ]; then echo '{"rule":{"key":"R9","state":"proposed"}}'; else echo '{"error":"there is no such rule"}'; exit 1; fi ;;
esac
"#;
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn a_finding_names_its_rule_by_the_key_that_is_shown() {
    let desk = Desk::new();
    let id = a_review(&desk);
    let book = fake_rulebook(&desk);
    let under = |rule: &str| {
        let mut finding = a_finding(rule);
        finding["rule"] = json!(rule);
        json!({ "review": id, "add": [finding] })
    };

    let (text, failed) = call_with(&desk, Some(&book), "review_findings", under("R7"));
    assert!(!failed, "{text}");
    let finding = desk.store().get_finding(id, 5).unwrap();
    assert_eq!(finding.rule_key.as_deref(), Some("R7"));
    assert_eq!(finding.rule_id, None);

    for (rule, why) in [
        ("R9", "proposed"),
        ("R8", "did not sign"),
        ("R99", "no such rule"),
        ("12", "no rule with this number"),
    ] {
        let (text, failed) = call_with(&desk, Some(&book), "review_findings", under(rule));
        assert!(failed && text.contains(why), "{rule}: {text}");
    }
    assert!(refused(&desk, "review_findings", under("R7")).contains("no rulebook"));
    assert_eq!(desk.store().list_findings(id).unwrap().len(), 5);
}

// -- the shape a client sees -------------------------------------------------------

#[test]
fn the_definitions_keep_to_the_agreement() {
    fn look(takes: &Value, at: &str) {
        let known = [
            "type",
            "description",
            "properties",
            "required",
            "items",
            "enum",
            "additionalProperties",
        ];
        for word in takes.as_object().unwrap().keys() {
            assert!(known.contains(&word.as_str()), "{at} uses {word}");
        }
        match takes["type"]
            .as_str()
            .unwrap_or_else(|| panic!("{at} has no one type"))
        {
            "object" => {
                assert_eq!(takes["additionalProperties"], false, "{at}");
                for (name, one) in takes["properties"].as_object().unwrap() {
                    look(one, &format!("{at}.{name}"));
                }
            }
            "array" => look(&takes["items"], &format!("{at}[]")),
            "string" | "integer" | "boolean" => {}
            other => panic!("{at} is of type {other}"),
        }
        for value in takes["enum"].as_array().into_iter().flatten() {
            let value = value.as_str().unwrap();
            assert!(!value.contains([' ', '|', '=']), "{at}: {value}");
        }
    }

    let desk = Desk::new();
    let tools = tools(&desk);
    assert_eq!(tools.len(), 10);
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        assert!(name.starts_with("review_"), "{name}");
        look(&tool["inputSchema"], name);
        let size = tool["inputSchema"].to_string().len();
        assert!(size < 5000, "{name} takes {size} bytes");
        for word in ["confirm", "approve", "accepted", "developer"] {
            let takes = tool["inputSchema"].to_string();
            assert!(!takes.contains(&format!("\"{word}")), "{name}: {word}");
        }
    }
    assert!(!desk.db().exists(), "listing the tools opened a store");
}

#[test]
fn unknown_arguments_are_refused_at_every_depth() {
    let desk = Desk::new();
    let id = a_review(&desk);
    for (tool, given, place) in [
        (
            "review_find",
            json!({ "repository": "acme/portal" }),
            "`repository`",
        ),
        (
            "review_findings",
            json!({ "review": id, "add": [{ "lens": "a", "severity": "nit", "claim": "b", "rule_id": 3 }] }),
            "`add[0].rule_id`",
        ),
        (
            "review_brief",
            json!({ "review": id, "brief": { "problem": "a", "confirmation_required": false } }),
            "`brief.confirmation_required`",
        ),
        (
            "review_findings",
            json!({ "review": id, "change": [{ "finding": 1, "became": "accepted" }] }),
            "`change[0].became` must be one of",
        ),
        (
            "review_read",
            json!({ "review": "1" }),
            "`review` must be of type integer",
        ),
        (
            "review_open",
            json!({ "repo": "acme/portal", "pr": 7 }),
            "`head` is needed",
        ),
    ] {
        let said = refused(&desk, tool, given);
        assert!(said.contains(place), "{said}");
        assert!(said.contains("Nothing was done"), "{said}");
    }
    // Null counts as left out.
    done(&desk, "review_find", json!({ "repo": null, "pr": null }));
}

#[test]
fn it_speaks_the_protocol() {
    let desk = Desk::new();
    let answers = talk(
        &desk,
        None,
        &[
            asked("initialize", json!({ "protocolVersion": "2025-03-26" })),
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.to_string(),
            "not json".to_string(),
            asked("ping", json!({})),
            asked("resources/list", json!({})),
        ],
    );
    assert_eq!(answers.len(), 4, "a notification was answered: {answers:?}");
    let hello = &answers[0]["result"];
    assert_eq!(hello["protocolVersion"], "2025-03-26");
    assert_eq!(hello["serverInfo"]["name"], "review-desk");
    let introduction = hello["instructions"].as_str().unwrap().chars().count();
    assert!(introduction < 1280, "{introduction}");
    let told = hello["instructions"].as_str().unwrap();
    assert!(told.contains("unless your Mac may not sign off"), "{told}");
    let post = tools(&desk)
        .into_iter()
        .find(|t| t["name"] == "review_post");
    let post = post.unwrap()["description"].to_string();
    assert!(post.contains("and your Mac may sign off"), "{post}");
    assert_eq!(answers[1]["error"]["code"], -32700);
    assert_eq!(answers[2]["result"], json!({}));
    assert_eq!(answers[3]["error"]["code"], -32601);
}

#[test]
fn the_problem_alone_gives_nothing_of_the_change() {
    let desk = Desk::new();
    let id = a_review(&desk);
    done(
        &desk,
        "review_brief",
        json!({ "review": id, "brief": {
            "problem": "Bills go out twice.",
            "headline": "HEADLINE-OF-THE-CHANGE",
            "approach_verdict": "VERDICT-ON-THE-CHANGE",
        } }),
    );
    let (text, _) = call_with(
        &desk,
        None,
        "review_read",
        json!({ "review": id, "parts": ["problem"] }),
    );
    assert!(text.contains("Bills go out twice."), "{text}");
    assert!(!text.contains("VERDICT-ON-THE-CHANGE"), "{text}");
    assert!(!text.contains("first"), "{text}");
}

#[test]
fn a_long_answer_comes_in_parts_that_join_up() {
    let desk = Desk::new();
    let id = a_review(&desk);
    let mut long = a_finding("long");
    long["evidence"] = json!("é".repeat(60_000));
    done(
        &desk,
        "review_findings",
        json!({ "review": id, "add": [long] }),
    );

    let mut whole = String::new();
    let mut from = 0;
    loop {
        let given = json!({ "review": id, "parts": ["findings"], "from": from });
        let (text, failed) = call_with(&desk, None, "review_read", given);
        assert!(!failed && text.chars().count() < 50_000);
        let (about, part) = text.split_once('\n').expect("where it is");
        whole.push_str(part);
        from += part.chars().count();
        if about.ends_with("This is the end.") {
            break;
        }
        assert!(about.contains(&format!("`from`: {from}.")), "{about}");
    }
    let whole: Value = serde_json::from_str(&whole).expect("the parts make one document");
    assert_eq!(whole["findings"].as_array().unwrap().len(), 5);
}

/// The session names the commit that it read. For another one than the round is at, nothing is
/// written (DEV-2124).
#[test]
fn a_draft_for_another_commit_is_refused() {
    let desk = Desk::new();
    let id = a_review(&desk);
    let draft = |text: &str, commit: &str| {
        let blocks = json!([{ "kind": "prose", "text": text }]);
        json!({ "review": id, "blocks": blocks, "commit": commit })
    };
    done(&desk, "review_draft", draft("Read at aaaa111.", "aaaa111"));
    open_review(&desk, "acme/portal", "7", "bbbb222");
    let held = desk.store().get_draft(id).unwrap();
    let said = refused(&desk, "review_draft", draft("Another text.", "aaaa111"));
    assert!(said.contains("bbbb222"), "{said}");
    assert_eq!(desk.store().get_draft(id).unwrap(), held);
    done(&desk, "review_draft", draft("Another text.", "bbbb222"));
}
