//! Nothing that was in a draft is overwritten without a copy, and what the developer typed
//! stays in it (DEV-1776).

mod common;

use std::sync::{Arc, Barrier};
use std::thread;

use common::{db_path, new_review, posted, shown, temp_store};
use review_desk_store::{
    Actor, Decision, Disposition, DraftStatus, DraftWriter, FindingDecision, FindingHunk, HunkLine,
    HunkLineMarker, NewDraft, NewDraftSection, NewFinding, ReviewEvent, Severity, Store,
    StoreError,
};

const AGENTS: &str = "The approach fits the ticket.\n\nOne thing is not checked yet.";

fn a_review(store: &Store) -> i64 {
    let id = store
        .create_review(new_review("acme/portal", 7, "head-one", 1))
        .unwrap()
        .id;
    for claim in ["A retry sends the bill twice", "The name is never trimmed"] {
        store
            .add_finding(
                id,
                NewFinding {
                    lens: "correctness".to_string(),
                    severity: Severity::Should,
                    claim: claim.to_string(),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    id
}

/// What a session writes: a prose block, and a block for each of these findings.
fn blocks(prose: &str, findings: &[(i64, &str)]) -> NewDraft {
    let mut sections = vec![NewDraftSection::prose(prose)];
    for (seq, text) in findings {
        sections.push(NewDraftSection::finding(
            *seq,
            format!("Title {seq}"),
            *text,
        ));
    }
    NewDraft {
        body: String::new(),
        status: DraftStatus::Ready,
        lint: None,
        sections: Some(sections),
    }
}

/// What the page saves: the whole text of the editor.
fn typed(body: impl Into<String>) -> NewDraft {
    NewDraft {
        body: body.into(),
        status: DraftStatus::Ready,
        lint: None,
        sections: None,
    }
}

const BOTH: &[(i64, &str)] = &[
    (1, "The customer gets two bills."),
    (2, "Two people look the same."),
];

/// The developer changes one line of the draft in the editor. Hands back their version.
fn an_edited_draft(store: &Store, id: i64) -> i64 {
    let draft = store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap()
        .draft;
    let text = draft
        .body
        .replace("The approach fits the ticket.", "I like the approach.");
    assert_ne!(text, draft.body);
    store.save_edited_draft(id, typed(text), None).unwrap();
    store.draft_edit(id).unwrap().expect("an edit").version
}

fn refused(result: review_desk_store::Result<review_desk_store::WrittenDraft>) -> String {
    let error = result.expect_err("refused");
    assert!(matches!(error, StoreError::DraftEdited { .. }), "{error}");
    assert!(error.is_refusal());
    error.to_string()
}

#[test]
fn every_way_to_change_a_draft_keeps_what_was_there() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let bodies = || -> Vec<String> {
        store
            .draft_versions(id)
            .unwrap()
            .into_iter()
            .map(|one| one.body)
            .collect()
    };
    let mut expected = Vec::new();
    let mut step = |what: &str, by: DraftWriter| {
        expected.push(store.get_draft(id).unwrap().body);
        assert_eq!(bodies(), expected, "after {what}");
        let last = store.draft_versions(id).unwrap().pop().unwrap();
        assert_eq!(last.written_by, Some(by), "after {what}");
        assert_eq!(last.version, expected.len() as i64);
    };

    store.put_draft(id, blocks(AGENTS, BOTH)).unwrap();
    step("a session's draft", DraftWriter::Session);
    let rewrite = Decision {
        text: Some("In my words.".to_string()),
        ..Decision::of(FindingDecision::Rewrite)
    };
    store
        .decide_finding(id, 1, &rewrite, Actor::Developer)
        .unwrap();
    step("a rewrite", DraftWriter::Decision);
    store
        .set_finding_disposition(id, 2, Disposition::HeldBack, None)
        .unwrap();
    step("a finding held back", DraftWriter::Finding);
    store
        .put_draft_sections(id, &[NewDraftSection::prose("Only this.")])
        .unwrap();
    step("new blocks", DraftWriter::Session);
    store.save_edited_draft(id, typed("Mine."), None).unwrap();
    step("the editor", DraftWriter::Developer);

    // The blocks are kept too, with the words that a rewrite replaced.
    let rewritten = store.draft_version(id, 2).unwrap();
    assert_eq!(rewritten.sections[1].text, "In my words.");
    assert_eq!(rewritten.sections[1].agent_text, BOTH[0].1);
}

#[test]
fn the_same_draft_again_is_no_new_version() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    for _ in 0..3 {
        store
            .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
            .unwrap();
    }
    assert_eq!(store.draft_versions(id).unwrap().len(), 1);
}

#[test]
fn a_refused_draft_leaves_no_version_and_no_change() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let edit = an_edited_draft(&store, id);
    let before = (
        store.get_draft(id).unwrap(),
        store.draft_versions(id).unwrap(),
        store.draft_edit(id).unwrap(),
    );
    refused(store.put_draft_from_session(id, blocks(AGENTS, BOTH), None));
    refused(store.put_draft_from_session(id, blocks(AGENTS, BOTH), Some(edit)));
    let after = (
        store.get_draft(id).unwrap(),
        store.draft_versions(id).unwrap(),
        store.draft_edit(id).unwrap(),
    );
    assert_eq!(before, after);
}

#[test]
fn a_refusal_says_what_to_read_and_what_is_missing() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let edit = an_edited_draft(&store, id);

    // Without the version, or with an old one: which to read.
    for named in [None, Some(edit - 1)] {
        let said = refused(store.put_draft_from_session(id, blocks(AGENTS, BOTH), named));
        assert!(said.contains(&format!("--version {edit}")), "{said}");
    }
    // With it: the line itself, whole.
    let said = refused(store.put_draft_from_session(id, blocks("Fine.", BOTH), Some(edit)));
    assert!(said.contains("“I like the approach.”"), "{said}");
    assert!(said.contains("ask them in a message"), "{said}");

    // And what it asks for is let through, with the blocks back.
    let theirs = AGENTS.replace("The approach fits the ticket.", "I like the approach.");
    let written = store
        .put_draft_from_session(id, blocks(&theirs, BOTH), Some(edit))
        .unwrap();
    assert!(written.draft.body.contains("I like the approach."));
    assert_eq!(store.draft_sections(id).unwrap().len(), 3);
}

#[test]
fn an_edit_that_was_taken_in_once_cannot_be_dropped_later() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let edit = an_edited_draft(&store, id);
    let theirs = "I like the approach.\n\nOne thing is not checked yet.";
    store
        .put_draft_from_session(id, blocks(theirs, BOTH), Some(edit))
        .unwrap();
    refused(store.put_draft_from_session(id, blocks("Shorter.", BOTH), Some(edit)));
}

#[test]
fn a_line_they_removed_does_not_come_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let prose = "The approach fits the ticket.\n\nOne thing is not checked yet.\n\nThanks!";
    let draft = store
        .put_draft_from_session(id, blocks(prose, BOTH), None)
        .unwrap()
        .draft;
    let text = draft
        .body
        .replace("One thing is not checked yet.\n\n", "")
        .replace("Thanks!\n\n", "");
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap();
    assert_eq!(edit.removed, ["One thing is not checked yet.", "Thanks!"]);
    assert!(edit.added.is_empty(), "{:?}", edit.added);

    let said = refused(store.put_draft_from_session(id, blocks(prose, BOTH), Some(edit.version)));
    assert!(said.contains("“One thing is not checked yet.”"), "{said}");

    // One word may be there for another reason. It is let through, and named.
    let short = "The approach fits the ticket.\n\nThanks!";
    let written = store
        .put_draft_from_session(id, blocks(short, BOTH), Some(edit.version))
        .unwrap();
    assert_eq!(written.came_back, ["Thanks!"]);
}

#[test]
fn a_finding_they_took_out_does_not_come_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let draft = store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap()
        .draft;
    let from = draft.body.find("### Should · F2").expect("a section");
    store
        .save_edited_draft(id, typed(&draft.body[..from]), None)
        .unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap();
    assert_eq!(edit.findings_removed, [2]);

    let said = refused(store.put_draft_from_session(id, blocks(AGENTS, BOTH), Some(edit.version)));
    assert!(said.contains("F2"), "{said}");
    store
        .put_draft_from_session(id, blocks(AGENTS, &BOTH[..1]), Some(edit.version))
        .unwrap();
}

#[test]
fn after_a_send_back_their_words_may_change_and_are_still_kept() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let edit = an_edited_draft(&store, id);
    let theirs = store.get_draft(id).unwrap().body;
    store
        .send_back_draft(id, "Shorter, please", &shown(&store, id))
        .unwrap();

    refused(store.put_draft_from_session(id, blocks("Short.", BOTH), None));
    store
        .put_draft_from_session(id, blocks("Short.", BOTH), Some(edit))
        .unwrap();
    assert_eq!(store.draft_version(id, edit).unwrap().body, theirs);
    assert_eq!(store.draft_edit(id).unwrap(), None);
    // From here it is an ordinary draft again.
    store
        .put_draft_from_session(id, blocks("Shorter.", BOTH), None)
        .unwrap();
}

#[test]
fn a_second_edit_adds_to_the_first() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    an_edited_draft(&store, id);
    let text = store.get_draft(id).unwrap().body;
    let text = text.replace("I like the approach.", "I like it.") + "\nAnd one more line.\n";
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap();
    assert_eq!(edit.added, ["I like it.", "And one more line."]);
    assert_eq!(edit.version, 3);
}

#[test]
fn a_kept_or_rewritten_finding_outlives_a_save_in_the_editor() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    store
        .decide_finding(
            id,
            1,
            &Decision::of(FindingDecision::Keep),
            Actor::Developer,
        )
        .unwrap();
    let body = store.get_draft(id).unwrap().body;
    store
        .save_edited_draft(id, typed(format!("{body}\nMy last line.\n")), None)
        .unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap();
    assert_eq!(edit.findings_kept, [1]);

    let without = blocks(&format!("{AGENTS}\n\nMy last line."), &BOTH[1..]);
    let error = store
        .put_draft_from_session(id, without, Some(edit.version))
        .unwrap_err();
    assert!(
        matches!(error, StoreError::DeveloperDecided { seq: 1, .. }),
        "{error}"
    );
}

#[test]
fn an_edit_that_cannot_be_read_is_not_taken_for_no_edit() {
    let (dir, store) = temp_store();
    let id = a_review(&store);
    an_edited_draft(&store, id);
    rusqlite::Connection::open(db_path(&dir))
        .unwrap()
        .execute("UPDATE drafts SET user_edit = '{'", [])
        .unwrap();
    assert!(store
        .put_draft_from_session(id, blocks("Mine now.", BOTH), Some(2))
        .is_err());
    assert!(store
        .get_draft(id)
        .unwrap()
        .body
        .contains("I like the approach."));
}

/// Rewritten words of a finding on a code line are in no body, only in its block. Saving the
/// editor drops the blocks, so this is where they could get lost.
#[test]
fn rewritten_words_that_sit_on_a_code_line_outlive_a_save_in_the_editor() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let line = |marker, text: &str| HunkLine {
        marker,
        text: text.to_string(),
    };
    let seq = store
        .add_finding(
            id,
            NewFinding {
                lens: "correctness".to_string(),
                severity: Severity::Should,
                claim: "The answer is not checked".to_string(),
                file: Some("jobs/Send.php".to_string()),
                line: Some(14),
                flagged_line: Some(14),
                hunk: Some(FindingHunk {
                    file: "jobs/Send.php".to_string(),
                    start_line: 13,
                    lines: vec![
                        line(HunkLineMarker::Unchanged, "{"),
                        line(HunkLineMarker::Added, "    return $answer;"),
                    ],
                }),
                ..Default::default()
            },
        )
        .unwrap()
        .seq;
    let findings = |text| [(seq, text)];
    store
        .put_draft_from_session(id, blocks(AGENTS, &findings("The agent's.")), None)
        .unwrap();
    let rewrite = Decision {
        text: Some("In my own words.".to_string()),
        ..Decision::of(FindingDecision::Rewrite)
    };
    store
        .decide_finding(id, seq, &rewrite, Actor::Developer)
        .unwrap();
    let kept = store.draft_versions(id).unwrap();
    assert_eq!(kept.len(), 2, "a version of its own");
    assert_eq!(kept[0].body, kept[1].body, "though the body is the same");
    let body = store.get_draft(id).unwrap().body;
    assert!(
        !body.contains("In my own words."),
        "it is on the line: {body}"
    );

    store
        .save_edited_draft(id, typed(format!("{body}\nMore.\n")), None)
        .unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let prose = format!("{AGENTS}\n\nMore.");
    let said = refused(store.put_draft_from_session(
        id,
        blocks(&prose, &findings("The agent's.")),
        Some(edit),
    ));
    assert!(said.contains("“In my own words.”"), "{said}");
    let theirs = blocks(&prose, &findings("In my own words."));
    store
        .put_draft_from_session(id, theirs, Some(edit))
        .unwrap();
    // It is a comment on the line again.
    assert_eq!(store.draft_threads(id).unwrap().len(), 1);
}

// -- two writers -------------------------------------------------------------------

#[test]
fn an_edit_begun_before_the_session_wrote_counts_only_what_they_changed() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let first = store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap()
        .draft;
    let in_the_editor = store.version_of(&first).unwrap();
    let newer = format!("{AGENTS}\n\nThe session found out more.");
    store
        .put_draft_from_session(id, blocks(&newer, BOTH), None)
        .unwrap();

    let text = first
        .body
        .replace("The approach fits the ticket.", "I like the approach.");
    store
        .save_edited_draft(id, typed(text), in_the_editor)
        .unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap();
    assert_eq!(edit.added, ["I like the approach."]);
    assert_eq!(edit.removed, ["The approach fits the ticket."]);
    assert!(store
        .draft_version(id, 2)
        .unwrap()
        .body
        .contains("The session found out more."));
}

#[test]
fn a_save_and_a_sessions_draft_at_the_same_moment_lose_neither_text() {
    // Either may come first. What has to hold both ways: each text that was accepted is a
    // version, the draft is the newest one, and it has the developer's line in it.
    let (mut saved_last, mut refused_sessions) = (0, 0);
    for round in 0..40 {
        let (dir, store) = temp_store();
        let id = a_review(&store);
        let first = store
            .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
            .unwrap()
            .draft;
        let base = store.version_of(&first).unwrap();
        let text = first
            .body
            .replace("The approach fits the ticket.", "I like the approach.");

        let start = Arc::new(Barrier::new(2));
        let (page, session) = (Store::open(db_path(&dir)).unwrap(), store);
        let (one, two) = (start.clone(), start);
        let developer = thread::spawn(move || {
            one.wait();
            if round % 2 == 0 {
                thread::yield_now();
            }
            page.save_edited_draft(id, typed(text), base)
        });
        let agent = thread::spawn(move || {
            two.wait();
            let done = session.put_draft_from_session(id, blocks("The session's.", BOTH), None);
            (done, session)
        });
        let theirs = developer
            .join()
            .unwrap()
            .expect("the page is never refused");
        let (done, store) = agent.join().unwrap();

        let now = store.get_draft(id).unwrap();
        let versions = store.draft_versions(id).unwrap();
        assert_eq!(versions.last().unwrap().body, now.body);
        assert_eq!(
            theirs.body, now.body,
            "what the page was told is what is there"
        );
        assert!(now.body.contains("I like the approach."));
        match done {
            Ok(written) => {
                saved_last += 1;
                assert!(versions.iter().any(|one| one.body == written.draft.body));
            }
            Err(error) => {
                refused_sessions += 1;
                assert!(matches!(error, StoreError::DraftEdited { .. }), "{error}");
            }
        }
    }
    assert_eq!(saved_last + refused_sessions, 40);
    println!("saved after the session: {saved_last}, session refused: {refused_sessions}");
}

#[test]
fn an_approved_or_posted_draft_is_as_closed_as_before() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let edit = an_edited_draft(&store, id);
    store
        .approve_draft(
            id,
            ReviewEvent::Comment,
            Actor::Developer,
            &shown(&store, id),
        )
        .unwrap();
    for _ in 0..2 {
        assert!(matches!(
            store.save_edited_draft(id, typed("Late."), None),
            Err(StoreError::DraftStatus { .. })
        ));
        assert!(matches!(
            store.put_draft_from_session(id, blocks("Late.", BOTH), Some(edit)),
            Err(StoreError::DraftStatus { .. })
        ));
        if store.get_draft(id).unwrap().status == DraftStatus::Approved {
            posted(&store, id);
        }
    }
}
