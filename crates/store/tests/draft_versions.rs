//! Nothing that was in a draft is overwritten without a copy, and what the developer typed
//! stays in it (DEV-1776).

mod common;

use std::sync::{Arc, Barrier};
use std::thread;

use common::{db_path, new_review, posted, shown, temp_store};
use review_desk_store::{
    Actor, DecidedBy, Decision, Disposition, DraftStatus, DraftStory, DraftWriter, FindingCarry,
    FindingChange, FindingDecision, FindingHunk, HunkLine, HunkLineMarker, NewDraft,
    NewDraftSection, NewFinding, ReviewEvent, RoundStatus, Severity, Store, StoreError,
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
                    why_it_matters: Some("It reaches the customer.".to_string()),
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
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    an_edited_draft_of(store, id)
}

fn an_edited_draft_of(store: &Store, id: i64) -> i64 {
    let draft = store.get_draft(id).unwrap();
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
    // In the text of the draft it is not on the line (DEV-1810).
    let said = refused(store.put_draft_from_session(
        id,
        blocks(
            &format!("{prose}\n\nIn my own words."),
            &findings("The agent's."),
        ),
        Some(edit),
    ));
    assert!(said.contains("“In my own words.”"), "{said}");
    let theirs = blocks(&prose, &findings("In my own words."));
    store
        .put_draft_from_session(id, theirs, Some(edit))
        .unwrap();
    // It is a comment on the line again.
    assert_eq!(store.draft_threads(id).unwrap().len(), 1);

    // And after a send-back (DEV-1804).
    send_back(&store, id);
    let said = refused(store.put_draft_from_session(
        id,
        blocks("Short.", &findings("The agent's.")),
        Some(edit),
    ));
    assert!(said.contains("“In my own words.”"), "{said}");
    let theirs = blocks("Short.", &findings("In my own words."));
    store
        .put_draft_from_session(id, theirs, Some(edit))
        .unwrap();
}

/// The developer edits the text of F2, and a session takes that in with its blocks.
fn their_words_in_f2(store: &Store, id: i64) -> (i64, NewDraft) {
    let draft = store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap()
        .draft;
    let text = draft.body.replace(BOTH[1].1, THEIRS);
    assert_ne!(text, draft.body);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let taken_in = blocks(AGENTS, &[BOTH[0], (2, THEIRS)]);
    store
        .put_draft_from_session(id, taken_in.clone(), Some(edit))
        .unwrap();
    (edit, taken_in)
}

const THEIRS: &str = "My own words on the name.";

#[test]
fn a_session_cannot_take_their_words_out_with_the_finding() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let (edit, taken_in) = their_words_in_f2(&store, id);
    let before = store.get_draft(id).unwrap();
    let fixed = FindingCarry {
        status: RoundStatus::Fixed,
        by: DecidedBy::Agent,
        checked: None,
        commit: None,
    };
    for error in [
        store
            .move_finding_from_session(id, 2, Disposition::HeldBack, None)
            .unwrap_err(),
        store
            .finding_became_from_session(id, 2, &fixed)
            .unwrap_err(),
    ] {
        assert!(
            matches!(error, StoreError::DeveloperDecided { seq: 2, .. }),
            "{error}"
        );
    }
    assert_eq!(store.get_draft(id).unwrap(), before);
    assert_eq!(store.draft_versions(id).unwrap().len(), 3);

    // A finding without a word of theirs is still the session's to move.
    store
        .move_finding_from_session(id, 1, Disposition::HeldBack, None)
        .unwrap();
    store
        .move_finding_from_session(id, 1, Disposition::InDraft, None)
        .unwrap();
    store
        .put_draft_from_session(id, taken_in, Some(edit))
        .unwrap();

    // Sent back, the draft is the session's to change.
    store
        .send_back_draft(id, "Without F2", &shown(&store, id))
        .unwrap();
    store
        .move_finding_from_session(id, 2, Disposition::HeldBack, None)
        .unwrap();
}

#[test]
fn a_finding_they_cut_later_takes_its_words_out_of_what_is_asked_for() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let (edit, _) = their_words_in_f2(&store, id);
    let cut = Decision::of(FindingDecision::Cut);
    store.decide_finding(id, 2, &cut, Actor::Developer).unwrap();
    store
        .put_draft_from_session(id, blocks(AGENTS, &BOTH[..1]), Some(edit))
        .unwrap();

    // The same when the draft is still the text they typed. It has no block to cut, so they
    // hold the finding back.
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let draft = store.put_draft(id, blocks(AGENTS, BOTH)).unwrap();
    let text = draft
        .body
        .replace(BOTH[1].1, THEIRS)
        .replace("The approach fits the ticket.", "I like the approach.");
    store.save_edited_draft(id, typed(text), None).unwrap();
    store
        .set_finding_disposition(id, 2, Disposition::HeldBack, Some("Not sure".to_string()))
        .unwrap();
    // What they typed outside the finding is asked for as before.
    let said = refused(store.put_draft_from_session(id, blocks(AGENTS, &BOTH[..1]), Some(2)));
    assert!(said.contains("“I like the approach.”"), "{said}");
    assert!(!said.contains(THEIRS), "{said}");
    let prose = AGENTS.replace("The approach fits the ticket.", "I like the approach.");
    store
        .put_draft_from_session(id, blocks(&prose, &BOTH[..1]), Some(2))
        .unwrap();

    // A line they wrote in the finding and in the text around it still has its place there.
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let draft = store.put_draft(id, blocks(AGENTS, BOTH)).unwrap();
    let text = draft
        .body
        .replace(BOTH[1].1, THEIRS)
        .replace("The approach fits the ticket.", THEIRS);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let prose = AGENTS.replace("The approach fits the ticket.", THEIRS);
    let both = blocks(&prose, &[BOTH[0], (2, THEIRS)]);
    store.put_draft_from_session(id, both, Some(2)).unwrap();
    store.decide_finding(id, 2, &cut, Actor::Developer).unwrap();
    let said = refused(store.put_draft_from_session(id, blocks(AGENTS, &BOTH[..1]), Some(2)));
    assert!(said.contains(THEIRS), "{said}");

    // Raised again, it has its place back, and so do their words.
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let (edit, taken_in_again) = their_words_in_f2(&store, id);
    store.decide_finding(id, 2, &cut, Actor::Developer).unwrap();
    store
        .decide_finding(
            id,
            2,
            &Decision::of(FindingDecision::RaiseAgain),
            Actor::Developer,
        )
        .unwrap();
    let said = refused(store.put_draft_from_session(id, blocks(AGENTS, BOTH), Some(edit)));
    assert!(said.contains(THEIRS), "{said}");
    store
        .put_draft_from_session(id, taken_in_again, Some(edit))
        .unwrap();
}

#[test]
fn words_they_gave_a_finding_later_are_the_ones_that_count() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let (edit, older) = their_words_in_f2(&store, id);
    // One of the new words is a line they had taken out before.
    let newest = format!("{}\n\nAnd it is in the export too.", BOTH[1].1);
    let rewrite = Decision {
        text: Some(newest.clone()),
        ..Decision::of(FindingDecision::Rewrite)
    };
    store
        .decide_finding(id, 2, &rewrite, Actor::Developer)
        .unwrap();
    let error = store
        .put_draft_from_session(id, older, Some(edit))
        .unwrap_err();
    assert!(
        matches!(error, StoreError::DeveloperDecided { seq: 2, .. }),
        "{error}"
    );
    store
        .put_draft_from_session(id, blocks(AGENTS, &[BOTH[0], (2, &newest)]), Some(edit))
        .unwrap();

    // They stay after an edit somewhere else in the text, which drops the blocks.
    let body = store.get_draft(id).unwrap().body;
    let text = body.replace("One thing is not checked yet.", "All of it is checked.");
    assert_ne!(text, body);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap();
    assert!(!edit.added.contains(&THEIRS.to_string()), "{edit:?}");
    let prose = AGENTS.replace("One thing is not checked yet.", "All of it is checked.");
    let said = refused(store.put_draft_from_session(
        id,
        blocks(&prose, &[BOTH[0], (2, "The agent's.")]),
        Some(edit.version),
    ));
    assert!(said.contains("And it is in the export too."), "{said}");
    store
        .put_draft_from_session(
            id,
            blocks(&prose, &[BOTH[0], (2, &newest)]),
            Some(edit.version),
        )
        .unwrap();
}

/// Review Desk writes the heading from the finding's grade, so a session cannot write another
/// one. The title is its to write.
#[test]
fn a_grade_changed_in_a_heading_is_named_and_a_title_is_asked_for() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let draft = store.put_draft(id, blocks(AGENTS, BOTH)).unwrap();
    let text = draft.body.replace(
        "### Should · F2 · Title 2",
        "### Nit · F2 · Names look alike",
    );
    assert_ne!(text, draft.body);
    store.save_edited_draft(id, typed(text), None).unwrap();

    let said = refused(store.put_draft_from_session(id, blocks(AGENTS, BOTH), Some(2)));
    assert!(
        said.contains("Give the block about F2 the title “Names look alike”"),
        "{said}"
    );
    let mut titled = blocks(AGENTS, BOTH);
    titled.sections.as_mut().unwrap()[2].title = Some("Names look alike".to_string());
    let written = store.put_draft_from_session(id, titled, Some(2)).unwrap();
    assert_eq!(written.not_in, ["### Nit · F2 · Names look alike"]);
    assert_eq!(written.draft.body.matches("Names look alike").count(), 2);
}

#[test]
fn a_kept_version_says_which_of_its_findings_posted() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store.put_draft(id, blocks(AGENTS, BOTH)).unwrap();
    store
        .move_finding_from_session(id, 2, Disposition::HeldBack, None)
        .unwrap();
    let posted = |version: i64| {
        let kept = store.draft_version(id, version).unwrap();
        let of = |block: &review_desk_store::KeptSection| (block.finding_seq, block.posted);
        kept.sections.iter().map(of).collect::<Vec<_>>()
    };
    assert_eq!(posted(1), [(None, true), (Some(1), true), (Some(2), true)]);
    assert_eq!(posted(2), [(None, true), (Some(1), true), (Some(2), false)]);
    // Held back is not the same as written on the code, which is not in the body either.
    let kept = store.draft_version(id, 2).unwrap();
    assert!(kept.comments().is_empty(), "{:?}", kept.comments());
}

#[test]
fn their_words_moved_out_of_a_finding_are_asked_for_when_a_session_holds_it_back() {
    let prose = format!("{AGENTS}\n\n{THEIRS}");
    for f2 in [Some("Other words."), Some(THEIRS), None] {
        let (_dir, store) = temp_store();
        let id = a_review(&store);
        let (edit, _) = their_words_in_f2(&store, id);
        let findings: Vec<_> = [BOTH[0]]
            .into_iter()
            .chain(f2.map(|text| (2, text)))
            .collect();
        store
            .put_draft_from_session(id, blocks(&prose, &findings), Some(edit))
            .unwrap();
        store
            .move_finding_from_session(id, 2, Disposition::HeldBack, None)
            .unwrap();
        let without = || blocks(AGENTS, &BOTH[..1]);
        let said = refused(store.put_draft_from_session(id, without(), Some(edit)));
        assert!(said.contains(THEIRS), "{f2:?}: {said}");

        // The developer holding it back themselves is another matter.
        store
            .set_finding_disposition(id, 2, Disposition::HeldBack, Some("Not sure".to_string()))
            .unwrap();
        store
            .put_draft_from_session(id, without(), Some(edit))
            .unwrap();

        // That move is over once the finding is in the draft again: the next one is new.
        store
            .move_finding_from_session(id, 2, Disposition::InDraft, None)
            .unwrap();
        let with_both = blocks(&prose, &[BOTH[0], (2, THEIRS)]);
        store
            .put_draft_from_session(id, with_both, Some(edit))
            .unwrap();
        store
            .move_finding_from_session(id, 2, Disposition::HeldBack, None)
            .unwrap();
        refused(store.put_draft_from_session(id, without(), Some(edit)));
    }
}

#[test]
fn findings_the_developer_tickets_take_their_words_with_them() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    their_words_in_f2(&store, id);
    store
        .ticket_rest_and_approve(id, None, Actor::Developer, &common::shown(&store, id))
        .unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap();
    assert!(edit.added.is_empty(), "{edit:?}");
}

/// A finding a session held back before the developer typed in its text: their words are newer.
#[test]
fn words_typed_into_a_finding_that_was_out_already_are_asked_for() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let text = store.put_draft(id, blocks(AGENTS, BOTH)).unwrap().body;
    store
        .put_draft_from_session(id, typed(text.clone()), None)
        .unwrap();
    store
        .move_finding_from_session(id, 2, Disposition::HeldBack, None)
        .unwrap();
    store
        .save_edited_draft(id, typed(text.replace(BOTH[1].1, THEIRS)), None)
        .unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let said = refused(store.put_draft_from_session(id, blocks(AGENTS, &BOTH[..1]), Some(edit)));
    assert!(said.contains(THEIRS), "{said}");
}

#[test]
fn a_heading_inside_a_finding_does_not_end_it() {
    let own = "### Why this matters\n\nThe name is on every bill.";
    let agents = "Two people look the same.\n\n### Seen in\n\nThe export.";
    // One heading is the developer's, the other one stood in the block the session wrote.
    for (before, after) in [
        (BOTH[1].1.to_string(), format!("{}\n\n{own}", BOTH[1].1)),
        (agents.to_string(), agents.replace("The export.", THEIRS)),
    ] {
        let end = "### Not checked\n\nThe old invoices.";
        let with_end = |findings: &[(i64, &str)]| {
            let mut new = blocks(AGENTS, findings);
            let sections = new.sections.as_mut().unwrap();
            sections.push(NewDraftSection::prose(end));
            new
        };
        let (_dir, store) = temp_store();
        let id = a_review(&store);
        let draft = store
            .put_draft(id, with_end(&[BOTH[0], (2, &before)]))
            .unwrap();
        let text = draft
            .body
            .replace(&before, &after)
            .replace("The old invoices.", "The invoices of last year.");
        store.save_edited_draft(id, typed(text), None).unwrap();
        let mut taken_in = with_end(&[BOTH[0], (2, &after)]);
        taken_in.sections.as_mut().unwrap()[3].text =
            end.replace("The old invoices.", "The invoices of last year.");
        store.put_draft_from_session(id, taken_in, Some(2)).unwrap();
        assert!(store
            .move_finding_from_session(id, 2, Disposition::HeldBack, None)
            .is_err());
        store
            .decide_finding(id, 2, &Decision::of(FindingDecision::Cut), Actor::Developer)
            .unwrap();
        // What they typed after the finding is not the finding's.
        let edit = store.draft_edit(id).unwrap().unwrap();
        assert_eq!(edit.added, ["The invoices of last year."]);
        // Not even after the session wrote it without the block, twice.
        for _ in 0..2 {
            let mut without = with_end(&BOTH[..1]);
            without.sections.as_mut().unwrap()[2].text =
                end.replace("The old invoices.", "The invoices of last year.");
            store.put_draft_from_session(id, without, Some(2)).unwrap();
        }
    }
}

// -- bringing a version back, and what the page says ----

fn story(store: &Store, id: i64) -> Option<DraftStory> {
    store.draft_history(id).unwrap().story
}

#[test]
fn a_version_brought_back_is_the_draft_again_and_nothing_is_lost() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let edit = an_edited_draft(&store, id);
    let first = store.draft_version(id, 1).unwrap();
    let theirs = store.draft_version(id, edit).unwrap();

    let back = store.bring_back_draft(id, 1).unwrap();
    assert_eq!(back.body, first.body);
    assert_eq!(back.status, DraftStatus::Ready);
    let kept = store.draft_versions(id).unwrap();
    assert_eq!(kept.len(), 3);
    assert_eq!(kept[1], theirs);
    // The blocks are back too, so the page's buttons work on the findings again.
    assert_eq!(kept[2].sections, first.sections);
    assert_eq!(kept[2].written_by, Some(DraftWriter::BroughtBack));
    assert_eq!(story(&store, id), Some(DraftStory::BroughtBack));

    // It is the developer's choice, so a session has to respect it.
    let said = refused(store.put_draft_from_session(id, blocks("Mine.", BOTH), None));
    assert!(said.contains("version 3"), "{said}");
    let said = refused(store.put_draft_from_session(id, blocks("Mine.", BOTH), Some(3)));
    assert!(said.contains("The approach fits the ticket."), "{said}");
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), Some(3))
        .unwrap();
}

#[test]
fn bringing_a_version_back_leaves_a_decision_as_it_is() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    store
        .decide_finding(id, 2, &Decision::of(FindingDecision::Cut), Actor::Developer)
        .unwrap();
    let back = store.bring_back_draft(id, 1).unwrap();
    assert!(back.body.contains("two bills"), "{}", back.body);
    assert!(!back.body.contains("look the same"), "{}", back.body);
    assert!(!store.get_finding(id, 2).unwrap().is_posted());
}

#[test]
fn only_an_earlier_version_of_a_draft_that_can_change_comes_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let edit = an_edited_draft(&store, id);
    for version in [0, edit, edit + 1] {
        assert!(store
            .bring_back_draft(id, version)
            .unwrap_err()
            .is_refusal());
    }
    store
        .approve_draft(
            id,
            ReviewEvent::Comment,
            Actor::Developer,
            &shown(&store, id),
        )
        .unwrap();
    let before = (
        store.get_draft(id).unwrap(),
        store.draft_versions(id).unwrap(),
    );
    let error = store.bring_back_draft(id, 1).unwrap_err();
    assert!(matches!(error, StoreError::DraftStatus { .. }), "{error}");
    store.post_draft(id, "gh-1").unwrap();
    assert!(store.bring_back_draft(id, 1).is_err());
    assert_eq!(store.get_draft(id).unwrap().body, before.0.body);
    assert_eq!(store.draft_versions(id).unwrap(), before.1);
}

#[test]
fn the_page_is_told_what_became_of_what_the_developer_typed() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    // A decision is not an edit of the text.
    store
        .decide_finding(
            id,
            1,
            &Decision::of(FindingDecision::Keep),
            Actor::Developer,
        )
        .unwrap();
    assert_eq!(story(&store, id), None);

    let edit = an_edited_draft_of(&store, id);
    let history = store.draft_history(id).unwrap();
    assert_eq!(history.story, Some(DraftStory::Edited));
    assert_eq!(history.meanwhile, None);

    let mine = "I like the approach.\n\nOne thing is not checked yet.";
    store
        .put_draft_from_session(id, blocks(mine, BOTH), Some(edit))
        .unwrap();
    assert_eq!(story(&store, id), Some(DraftStory::ChangesTakenIn));

    store
        .send_back_draft(id, "Shorter", &shown(&store, id))
        .unwrap();
    assert_eq!(story(&store, id), Some(DraftStory::ChangesTakenIn));
    store
        .put_draft_from_session(id, blocks("Short.", BOTH), Some(edit))
        .unwrap();
    assert_eq!(story(&store, id), Some(DraftStory::RewrittenAfterSendBack));
}

#[test]
fn the_page_says_their_changes_are_in_only_when_every_one_is() {
    // A line they removed that was let through is a change of theirs that is not in.
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let prose = "The approach fits the ticket.\n\nThanks!";
    let draft = store
        .put_draft_from_session(id, blocks(prose, BOTH), None)
        .unwrap()
        .draft;
    let text = draft.body.replace("Thanks!\n\n", "");
    assert_ne!(text, draft.body);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let written = store
        .put_draft_from_session(id, blocks(prose, BOTH), Some(edit))
        .unwrap();
    assert_eq!(written.came_back, ["Thanks!"]);
    assert_eq!(story(&store, id), Some(DraftStory::ChangesPartlyTakenIn));
    store
        .put_draft_from_session(
            id,
            blocks("The approach fits the ticket.", BOTH),
            Some(edit),
        )
        .unwrap();
    assert_eq!(story(&store, id), Some(DraftStory::ChangesTakenIn));

    // Nor is a line of theirs that left with a finding they cut afterwards.
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let draft = store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap()
        .draft;
    let theirs = "Two people are taken for one.";
    let text = draft.body.replace(BOTH[1].1, theirs);
    assert_ne!(text, draft.body);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    store
        .put_draft_from_session(id, blocks(AGENTS, &[BOTH[0], (2, theirs)]), Some(edit))
        .unwrap();
    assert_eq!(story(&store, id), Some(DraftStory::ChangesTakenIn));
    store
        .decide_finding(id, 2, &Decision::of(FindingDecision::Cut), Actor::Developer)
        .unwrap();
    assert!(!store.get_draft(id).unwrap().body.contains(theirs));
    assert_eq!(story(&store, id), Some(DraftStory::ChangesPartlyTakenIn));
    // Also when the agent writes it again without the finding, as it may.
    store
        .put_draft_from_session(id, blocks(AGENTS, &BOTH[..1]), Some(edit))
        .unwrap();
    assert_eq!(story(&store, id), Some(DraftStory::ChangesPartlyTakenIn));

    // New words they gave the finding with Rewrite are a change of theirs that is in.
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    their_words_in_f2(&store, id);
    let rewrite = Decision {
        text: Some("Newer words of mine.".to_string()),
        ..Decision::of(FindingDecision::Rewrite)
    };
    store
        .decide_finding(id, 2, &rewrite, Actor::Developer)
        .unwrap();
    assert_eq!(story(&store, id), Some(DraftStory::ChangesTakenIn));

    // Nor is a grade they changed in a heading.
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let draft = store.put_draft(id, blocks(AGENTS, BOTH)).unwrap();
    let text = draft.body.replace("### Should · F2", "### Nit · F2");
    store.save_edited_draft(id, typed(text), None).unwrap();
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), Some(2))
        .unwrap();
    assert_eq!(story(&store, id), Some(DraftStory::ChangesPartlyTakenIn));
}

#[test]
fn a_draft_written_while_the_developer_typed_is_named_until_the_draft_is_another() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let first = store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap()
        .draft;
    let began = store.version_of(&first).unwrap();
    let theirs = blocks("The session went on.", BOTH);
    store.put_draft_from_session(id, theirs, None).unwrap();
    let text = first.body.replace("fits the ticket", "is mine");
    store.save_edited_draft(id, typed(text), began).unwrap();

    let history = store.draft_history(id).unwrap();
    assert_eq!(history.meanwhile, Some(2));
    assert!(history.versions[1].body.contains("The session went on."));

    let mine = AGENTS.replace("fits the ticket", "is mine");
    store
        .put_draft_from_session(id, blocks(&mine, BOTH), Some(3))
        .unwrap();
    assert_eq!(store.draft_history(id).unwrap().meanwhile, None);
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
fn lines_put_in_another_order_are_an_edit_too() {
    let prose = "First of all.\n\nThen this one.";
    let turned = "Then this one.\n\nFirst of all.";
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let draft = store
        .put_draft_from_session(id, blocks(prose, BOTH), None)
        .unwrap()
        .draft;
    let text = draft.body.replace(prose, turned);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap();
    assert!(edit.moved && edit.added.is_empty() && edit.removed.is_empty());
    assert_eq!(story(&store, id), Some(DraftStory::Edited));

    let said = refused(store.put_draft_from_session(id, blocks(prose, BOTH), None));
    assert!(said.contains("some moved"), "{said}");
    // Once it has read their text, the order is not enforced. The page tells the two apart.
    store
        .put_draft_from_session(id, blocks(prose, BOTH), Some(2))
        .unwrap();
    assert_eq!(story(&store, id), Some(DraftStory::ChangesPartlyTakenIn));
    store
        .put_draft_from_session(id, blocks(turned, BOTH), Some(2))
        .unwrap();
    assert_eq!(story(&store, id), Some(DraftStory::ChangesTakenIn));

    // The same for a version brought back that differs only in its order.
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    for text in [prose, turned] {
        store
            .put_draft_from_session(id, blocks(text, BOTH), None)
            .unwrap();
    }
    store.bring_back_draft(id, 1).unwrap();
    assert_eq!(store.draft_edit(id).unwrap().unwrap().version, 3);
    refused(store.put_draft_from_session(id, blocks(turned, BOTH), None));
}

/// A page that read the draft a moment ago has to name that version, not the newest one.
#[test]
fn a_draft_is_known_by_its_text_after_a_session_wrote_another() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let read = store.put_draft(id, blocks(AGENTS, BOTH)).unwrap();
    let newer = store.put_draft(id, blocks("Another text.", BOTH)).unwrap();
    assert_eq!(store.version_of(&read).unwrap(), Some(1));
    assert_eq!(store.version_of(&newer).unwrap(), Some(2));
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

// -- what bringing a version back would undo ----

fn changes(store: &Store, id: i64) -> Vec<(i64, i64, FindingChange)> {
    store
        .draft_history(id)
        .unwrap()
        .changed_since
        .into_iter()
        .map(|one| (one.version, one.finding_seq, one.change))
        .collect()
}

const THEY_TOOK_IT_OUT: FindingChange = FindingChange::TakenOut { by_developer: true };
const TAKEN_OUT: FindingChange = FindingChange::TakenOut {
    by_developer: false,
};

const MINE: &str = "I like the approach.\n\nOne thing is not checked yet.";

/// Version 1 with blocks, version 2 typed, version 3 with their changes in blocks, then `act`.
fn typed_and_then(act: impl FnOnce(&Store, i64)) -> (tempfile::TempDir, Store, i64) {
    let (dir, store) = temp_store();
    let id = a_review(&store);
    an_edited_draft(&store, id);
    store
        .put_draft_from_session(id, blocks(MINE, BOTH), Some(2))
        .unwrap();
    assert_eq!(changes(&store, id), []);
    act(&store, id);
    (dir, store, id)
}

fn decide(store: &Store, id: i64, decision: FindingDecision) {
    let decision = Decision {
        note: Some("Checked it.".to_string()),
        ..Decision::of(decision)
    };
    store
        .decide_finding(id, 2, &decision, Actor::Developer)
        .unwrap();
}

#[test]
fn a_typed_version_says_which_finding_they_took_out_since() {
    type Act = fn(&Store, i64);
    let ways: [(&str, Act); 4] = [
        ("cut", |store, id| decide(store, id, FindingDecision::Cut)),
        ("withdrawn", |store, id| {
            decide(store, id, FindingDecision::Withdraw)
        }),
        ("ticketed", |store, id| {
            decide(store, id, FindingDecision::ToTicket)
        }),
        ("moved on the page", |store, id| {
            store
                .set_finding_disposition(id, 2, Disposition::HeldBack, None)
                .unwrap();
        }),
    ];
    for (what, act) in ways {
        let (_dir, store, id) = typed_and_then(act);
        // Not version 1: its blocks are composed again, so F2 stays out.
        assert_eq!(changes(&store, id), [(2, 2, THEY_TOOK_IT_OUT)], "{what}");
        // It is true: the text comes back as it was, with the finding in it.
        let typed = store.draft_version(id, 2).unwrap().body;
        assert!(!store.get_draft(id).unwrap().body.contains("· F2"));
        assert_eq!(store.bring_back_draft(id, 2).unwrap().body, typed, "{what}");
        assert!(typed.contains("### Should · F2"), "{what}");
        // It is in the draft now, so bringing another version back adds nothing.
        assert_eq!(changes(&store, id), [], "{what}");
    }
}

#[test]
fn a_typed_version_does_not_say_they_did_what_a_session_did() {
    let (_dir, store, id) = typed_and_then(|store, id| {
        store
            .move_finding_from_session(id, 2, Disposition::HeldBack, None)
            .unwrap();
    });
    assert_eq!(changes(&store, id), [(2, 2, TAKEN_OUT)]);
    // Raised again, it posts anyway.
    decide(&store, id, FindingDecision::Keep);
    assert_eq!(changes(&store, id), []);
}

#[test]
fn a_typed_version_says_which_grade_they_changed_since() {
    let regrade = |store: &Store, id, severity| {
        let decision = Decision {
            severity: Some(severity),
            ..Decision::of(FindingDecision::Regrade)
        };
        store
            .decide_finding(id, 2, &decision, Actor::Developer)
            .unwrap();
    };
    let (_dir, store, id) = typed_and_then(|store, id| regrade(store, id, Severity::Nit));
    let change = FindingChange::Regraded {
        was: Severity::Should,
        now: Severity::Nit,
    };
    assert_eq!(changes(&store, id), [(2, 2, change)]);
    assert!(store.get_draft(id).unwrap().body.contains("### Nit · F2"));
    regrade(&store, id, Severity::Should);
    assert_eq!(changes(&store, id), []);

    // A grade they typed into a heading themselves is no change of the finding.
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let draft = store.put_draft(id, blocks(AGENTS, BOTH)).unwrap();
    let text = draft.body.replace("### Should · F2", "### Nit · F2");
    store.save_edited_draft(id, typed(text), None).unwrap();
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), Some(2))
        .unwrap();
    assert_eq!(changes(&store, id), []);
}

#[test]
fn a_row_of_the_index_is_the_finding_too_and_a_title_that_names_one_is_not() {
    let row = "| 🟠 Should · F2 | here | Like · F1 · before | Open · on the code |";
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft(id, typed(format!("Look.\n\n{row}")))
        .unwrap();
    store
        .save_edited_draft(id, typed("Nothing."), None)
        .unwrap();
    for seq in [1, 2] {
        store
            .set_finding_disposition(id, seq, Disposition::HeldBack, None)
            .unwrap();
    }
    assert_eq!(changes(&store, id), [(1, 2, THEY_TOOK_IT_OUT)]);
}

#[test]
fn a_cut_after_a_send_back_is_theirs_too() {
    // The rewrite after a send-back ends the edit, so only the decision says who it was.
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    an_edited_draft(&store, id);
    store
        .send_back_draft(id, "Shorter", &shown(&store, id))
        .unwrap();
    store
        .put_draft_from_session(id, blocks("Short.", BOTH), Some(2))
        .unwrap();
    assert_eq!(store.draft_edit(id).unwrap(), None);
    decide(&store, id, FindingDecision::Cut);
    assert_eq!(changes(&store, id), [(2, 2, THEY_TOOK_IT_OUT)]);
}

#[test]
fn a_grade_is_said_only_when_it_changed_after_that_version() {
    let regrade = Decision {
        severity: Some(Severity::Nit),
        ..Decision::of(FindingDecision::Regrade)
    };
    let (dir, store, id) = typed_and_then(|store, id| {
        store
            .decide_finding(id, 2, &regrade, Actor::Developer)
            .unwrap();
    });
    let decided_at = |seconds: i64| {
        rusqlite::Connection::open(db_path(&dir))
            .unwrap()
            .execute(
                "UPDATE outcomes SET occurred_at = ?2 WHERE review_id = ?1",
                rusqlite::params![id, store.get_draft(id).unwrap().updated_at + seconds],
            )
            .unwrap();
    };
    let change = FindingChange::Regraded {
        was: Severity::Should,
        now: Severity::Nit,
    };
    // Said at the earlier version, and not of the draft that it became.
    store.bring_back_draft(id, 2).unwrap();
    decided_at(1000);
    assert_eq!(changes(&store, id), [(2, 2, change)]);
    // Typed after the decision, the old grade is their own word and no change since.
    decided_at(-1000);
    assert_eq!(changes(&store, id), []);
}

// -- words they gave a finding, after a send-back (DEV-1804) -------------------------

const REWRITTEN: &str = "In my words.";

fn rewrite(store: &Store, id: i64, text: &str) {
    let decision = Decision {
        text: Some(text.to_string()),
        ..Decision::of(FindingDecision::Rewrite)
    };
    store
        .decide_finding(id, 1, &decision, Actor::Developer)
        .unwrap();
}

fn send_back(store: &Store, id: i64) {
    store
        .send_back_draft(id, "Shorter, please", &shown(store, id))
        .unwrap();
}

/// The developer rewrites F1, and then changes a line somewhere else in the editor.
fn rewritten_and_then_edited(store: &Store, id: i64) -> i64 {
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    rewrite(store, id, REWRITTEN);
    an_edited_draft_of(store, id)
}

/// A session cannot give F1 other words or leave it out, and that changes nothing. With the
/// words of the developer in it the draft is written, and everything else in it is new.
fn f1_keeps(store: &Store, id: i64, words: &str, prose: &str) {
    let edit = store.draft_edit(id).unwrap().map(|edit| edit.version);
    let before = store.draft_versions(id).unwrap();
    let other = (2, "Shorter too.");
    for without in [
        blocks(prose, &[(1, "The agent's."), other]),
        blocks(prose, &[other]),
    ] {
        let error = store
            .put_draft_from_session(id, without, edit)
            .expect_err("their words are not in it");
        assert!(error.is_refusal(), "{error}");
        assert_eq!(store.draft_versions(id).unwrap(), before);
    }
    store
        .put_draft_from_session(id, blocks(prose, &[(1, words), other]), edit)
        .unwrap();
    let body = store.get_draft(id).unwrap().body;
    assert!(
        body.contains(words) && body.contains(other.1) && body.contains(prose),
        "{body}"
    );
}

#[test]
fn rewritten_words_stay_after_an_edit_and_a_send_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    rewritten_and_then_edited(&store, id);
    send_back(&store, id);
    f1_keeps(&store, id, REWRITTEN, "Short.");
}

#[test]
fn rewritten_words_stay_when_the_edit_came_first() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let edit = an_edited_draft(&store, id);
    store
        .put_draft_from_session(id, blocks(MINE, BOTH), Some(edit))
        .unwrap();
    rewrite(&store, id, REWRITTEN);
    send_back(&store, id);
    f1_keeps(&store, id, REWRITTEN, "Short.");
    f1_keeps(&store, id, REWRITTEN, "Shorter still.");
}

#[test]
fn rewritten_words_stay_without_a_send_back_in_both_orders() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    rewritten_and_then_edited(&store, id);
    f1_keeps(&store, id, REWRITTEN, MINE);

    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let edit = an_edited_draft(&store, id);
    store
        .put_draft_from_session(id, blocks(MINE, BOTH), Some(edit))
        .unwrap();
    rewrite(&store, id, REWRITTEN);
    f1_keeps(&store, id, REWRITTEN, MINE);
}

#[test]
fn rewritten_words_stay_in_every_draft_after_a_send_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    rewritten_and_then_edited(&store, id);
    send_back(&store, id);
    f1_keeps(&store, id, REWRITTEN, "Short.");
    assert_eq!(story(&store, id), Some(DraftStory::RewrittenAfterSendBack));
    f1_keeps(&store, id, REWRITTEN, "Shorter still.");
    send_back(&store, id);
    f1_keeps(&store, id, REWRITTEN, "The shortest.");
    assert_eq!(story(&store, id), Some(DraftStory::RewrittenAfterSendBack));
}

#[test]
fn rewritten_words_stay_when_a_session_took_the_edit_in_before_the_send_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    rewritten_and_then_edited(&store, id);
    f1_keeps(&store, id, REWRITTEN, MINE);
    send_back(&store, id);
    f1_keeps(&store, id, REWRITTEN, "Short.");
}

#[test]
fn the_newest_of_two_rewrites_stays_after_a_send_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    rewritten_and_then_edited(&store, id);
    f1_keeps(&store, id, REWRITTEN, MINE);
    rewrite(&store, id, "In better words.");
    send_back(&store, id);
    f1_keeps(&store, id, "In better words.", "Short.");
    f1_keeps(&store, id, "In better words.", "Shorter still.");
    let body = store.get_draft(id).unwrap().body;
    assert!(!body.contains(REWRITTEN), "{body}");
    // The block protects itself, so nothing is left of the edit to name.
    assert_eq!(store.draft_edit(id).unwrap(), None);
}

#[test]
fn rewritten_words_stay_when_they_edit_a_draft_they_sent_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    rewritten_and_then_edited(&store, id);
    send_back(&store, id);
    let body = store.get_draft(id).unwrap().body;
    store
        .save_edited_draft(id, typed(format!("{body}\nMy last line.\n")), None)
        .unwrap();
    f1_keeps(&store, id, REWRITTEN, "Short.\n\nMy last line.");
}

/// What they left in a finding they had rewritten is what counts, also when they went on in
/// the editor.
#[test]
fn a_rewrite_they_went_on_with_in_the_editor_stays_as_they_left_it() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    rewrite(&store, id, "In my words.\n\nThis line is too much.");
    let body = store.get_draft(id).unwrap().body;
    let text = body
        .replace(REWRITTEN, "In my own words.")
        .replace("This line is too much.\n", "");
    store.save_edited_draft(id, typed(text), None).unwrap();
    send_back(&store, id);
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let back = "In my own words.\n\nThis line is too much.";
    let said = refused(store.put_draft_from_session(
        id,
        blocks("Short.", &[(1, back), BOTH[1]]),
        Some(edit),
    ));
    assert!(said.contains("“This line is too much.”"), "{said}");
    f1_keeps(&store, id, "In my own words.", "Short.");
}

/// Only Rewrite does this. Words they typed into a finding in the editor alone may change.
#[test]
fn words_only_typed_in_the_editor_may_change_after_a_send_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let (edit, _) = their_words_in_f2(&store, id);
    rewrite(&store, id, REWRITTEN);
    send_back(&store, id);
    store
        .put_draft_from_session(id, blocks("Short.", &[(1, REWRITTEN), BOTH[1]]), Some(edit))
        .unwrap();
    assert_eq!(store.draft_edit(id).unwrap(), None);
}

#[test]
fn a_title_they_gave_a_finding_stays_after_an_edit_and_a_send_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    let decision = Decision {
        title: Some("Billed twice".to_string()),
        ..Decision::of(FindingDecision::Rewrite)
    };
    store
        .decide_finding(id, 1, &decision, Actor::Developer)
        .unwrap();
    let edit = an_edited_draft_of(&store, id);
    send_back(&store, id);

    let mut draft = blocks("Short.", BOTH);
    let said = refused(store.put_draft_from_session(id, draft.clone(), Some(edit)));
    assert!(
        said.contains("Give the block about F1 the title “Billed twice”"),
        "{said}"
    );
    draft.sections.as_mut().unwrap()[1].title = Some("Billed twice".to_string());
    store.put_draft_from_session(id, draft, Some(edit)).unwrap();
}

/// Keep says that a finding stays, not that its words do.
#[test]
fn words_typed_into_a_finding_they_only_kept_may_change_after_a_send_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    decide(&store, id, FindingDecision::Keep);
    let body = store.get_draft(id).unwrap().body;
    let mine = "Nobody can tell them apart.";
    let text = body.replace(BOTH[1].1, mine);
    assert_ne!(text, body);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap();
    assert_eq!(edit.findings_kept, [2]);
    assert_eq!(edit.added, [mine]);
    send_back(&store, id);
    store
        .put_draft_from_session(id, blocks("Short.", BOTH), Some(edit.version))
        .unwrap();
    assert_eq!(store.draft_edit(id).unwrap(), None);
}

/// The rest of the edit is free again: a finding they took out of the text, and an order.
#[test]
fn only_the_rewritten_finding_is_left_of_an_edit_after_a_send_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    rewrite(&store, id, REWRITTEN);
    let body = store.get_draft(id).unwrap().body;
    let (first, second) = AGENTS.split_once("\n\n").unwrap();
    let without = body.split("### Should · F2").next().unwrap();
    let text = without.replace(AGENTS, &format!("{second}\n\n{first}"));
    assert_ne!(text, without);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap();
    assert!(edit.moved && edit.findings_removed == [2], "{edit:?}");
    send_back(&store, id);
    f1_keeps(&store, id, REWRITTEN, "Short.");
    let left = store.draft_edit(id).unwrap().unwrap();
    assert_eq!(left.added, [REWRITTEN]);
    assert_eq!(left.findings_kept, [1]);
    assert!(!left.moved && left.removed.is_empty(), "{left:?}");
}

// -- in the finding they wrote them for (DEV-1810) ----------------------------------

/// Their words are in the draft, but under the other finding.
fn under_f2(prose: &str, words: &str) -> NewDraft {
    let f2 = format!("{}\n\n{words}", BOTH[1].1);
    blocks(prose, &[(1, "The agent's."), (2, &f2)])
}

#[test]
fn rewritten_words_under_another_finding_are_not_in_the_draft() {
    for sent_back in [false, true] {
        let (_dir, store) = temp_store();
        let id = a_review(&store);
        let edit = rewritten_and_then_edited(&store, id);
        if sent_back {
            send_back(&store, id);
        }
        let said = refused(store.put_draft_from_session(id, under_f2(MINE, REWRITTEN), Some(edit)));
        assert!(
            said.contains("The block about F1 lacks 1 line they wrote")
                && said.contains(&format!("“{REWRITTEN}”")),
            "{said}"
        );
        f1_keeps(&store, id, REWRITTEN, MINE);
    }
}

/// The page asks the same check what became of their changes.
#[test]
fn words_they_moved_out_of_a_finding_themselves_stay_where_they_put_them() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    rewrite(&store, id, "In my words.\n\nThis belongs to all of it.");
    let moving = "This belongs to all of it.";
    let body = store.get_draft(id).unwrap().body;
    let text = body.replace(&format!("\n\n{moving}"), "");
    let text = text.replace(AGENTS, &format!("{AGENTS}\n\n{moving}"));
    assert_ne!(text, body);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let prose = format!("{AGENTS}\n\n{moving}");
    store
        .put_draft_from_session(id, blocks(&prose, &[(1, REWRITTEN), BOTH[1]]), Some(edit))
        .unwrap();
}

#[test]
fn a_part_of_a_rewrite_under_a_heading_of_its_own_stays_in_the_finding() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    let words = "In my words.\n\n### How to see it\n\nSend it twice.";
    rewrite(&store, id, words);
    let edit = an_edited_draft_of(&store, id);
    let f2 = format!("{}\n\nSend it twice.", BOTH[1].1);
    let moved = [(1, "In my words.\n\n### How to see it"), (2, f2.as_str())];
    let said = refused(store.put_draft_from_session(id, blocks(MINE, &moved), Some(edit)));
    assert!(said.contains("“Send it twice.”"), "{said}");
    f1_keeps(&store, id, words, MINE);
}

/// Only the words of a rewrite have a place. What they typed into another finding may move.
#[test]
fn words_only_typed_into_a_finding_may_stand_under_another_one() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    decide(&store, id, FindingDecision::Keep);
    let body = store.get_draft(id).unwrap().body;
    let mine = "Nobody can tell them apart.";
    let text = body.replace(BOTH[1].1, mine);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let f1 = format!("{}\n\n{mine}", BOTH[0].1);
    store
        .put_draft_from_session(id, blocks(AGENTS, &[(1, &f1), (2, "See F1.")]), Some(edit))
        .unwrap();
}

/// DEV-1811: the words of a finding that was cut are not asked for, and are again once it is
/// raised again, also when a draft was written after a send-back in between.
#[test]
fn a_rewritten_finding_that_was_cut_after_a_send_back_has_its_words_when_raised_again() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let edit = rewritten_and_then_edited(&store, id);
    f1_keeps(&store, id, REWRITTEN, MINE);
    send_back(&store, id);
    let act = |decision| {
        store
            .decide_finding(id, 1, &Decision::of(decision), Actor::Developer)
            .unwrap()
    };
    act(FindingDecision::Cut);
    store
        .put_draft_from_session(id, blocks("Short.", &BOTH[1..]), Some(edit))
        .unwrap();
    act(FindingDecision::RaiseAgain);
    f1_keeps(&store, id, REWRITTEN, "Short.");
}

/// Review Desk writes the row of the index and the heading, so they are not asked for in the block.
#[test]
fn a_row_or_a_grade_they_changed_for_a_rewritten_finding_is_let_through() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    rewrite(&store, id, REWRITTEN);
    let body = store.get_draft(id).unwrap().body;
    let text = body
        .replace("### Should · F1 ·", "### Blocker · F1 ·")
        .replace("| Title 1 | Open", "| Title 1, twice | Open");
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let written = store
        .put_draft_from_session(id, blocks(AGENTS, &[(1, REWRITTEN), BOTH[1]]), Some(edit))
        .unwrap();
    assert_eq!(written.not_in.len(), 2, "{:?}", written.not_in);
}

const CLOSING: &str = "Not checked: the email.";

/// Prose, F1, a paragraph, F2 and a closing line. A block without a heading says nothing about
/// where the finding before it ends.
fn with_prose_after(f1: &str, between: &str, f2: &str, closing: &str) -> NewDraft {
    NewDraft {
        sections: Some(vec![
            NewDraftSection::prose(AGENTS),
            NewDraftSection::finding(1, "Title 1", f1),
            NewDraftSection::prose(between),
            NewDraftSection::finding(2, "Title 2", f2),
            NewDraftSection::prose(closing),
        ]),
        ..blocks("", &[])
    }
}

#[test]
fn text_after_a_rewritten_finding_is_not_asked_for_in_it() {
    let between = "Both have the same cause.";
    let (new_between, new_closing) = (
        "Both have one and the same cause.",
        "Not checked: the email and the PDF.",
    );
    for sent_back in [false, true] {
        let (_dir, store) = temp_store();
        let id = a_review(&store);
        let first = with_prose_after(BOTH[0].1, between, BOTH[1].1, CLOSING);
        store.put_draft_from_session(id, first, None).unwrap();
        let theirs = ["In my words.", "In my words too."];
        for (seq, text) in [(1, theirs[0]), (2, theirs[1])] {
            let decision = Decision {
                text: Some(text.to_string()),
                ..Decision::of(FindingDecision::Rewrite)
            };
            store
                .decide_finding(id, seq, &decision, Actor::Developer)
                .unwrap();
        }
        let body = store.get_draft(id).unwrap().body;
        let text = body
            .replace(between, new_between)
            .replace(CLOSING, new_closing);
        store.save_edited_draft(id, typed(text), None).unwrap();
        let edit = store.draft_edit(id).unwrap().unwrap().version;
        if sent_back {
            send_back(&store, id);
        }
        let swapped = with_prose_after(theirs[1], new_between, theirs[0], new_closing);
        let said = refused(store.put_draft_from_session(id, swapped, Some(edit)));
        assert!(said.contains("The block about F1 lacks"), "{said}");
        let as_they_left_it = with_prose_after(theirs[0], new_between, theirs[1], new_closing);
        store
            .put_draft_from_session(id, as_they_left_it, Some(edit))
            .unwrap();
    }
}

#[test]
fn a_line_of_a_rewrite_they_put_into_a_section_of_their_own_may_stay_there() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    let words = "In my words.\n\nThis belongs to all of it.";
    let decision = Decision {
        text: Some(words.to_string()),
        ..Decision::of(FindingDecision::Rewrite)
    };
    store
        .decide_finding(id, 2, &decision, Actor::Developer)
        .unwrap();
    let section = "### In general\n\nThis belongs to all of it.";
    let body = store.get_draft(id).unwrap().body;
    let text = body.replace("This belongs to all of it.", section);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let mut draft = blocks(AGENTS, &[BOTH[0], (2, "In my words.")]);
    let sections = draft.sections.as_mut().unwrap();
    sections.push(NewDraftSection::prose(section));
    store.put_draft_from_session(id, draft, Some(edit)).unwrap();
}

/// A line they typed between two lines of the rewrite is in the finding without a doubt.
#[test]
fn a_line_typed_into_the_middle_of_a_rewrite_has_its_place() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    rewrite(&store, id, "In my words.\n\nAnd that is all.");
    let more = "It happens every night.";
    let body = store.get_draft(id).unwrap().body;
    let text = body.replace(REWRITTEN, &format!("{REWRITTEN}\n\n{more}"));
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let f2 = format!("{}\n\n{more}", BOTH[1].1);
    let moved = [(1, "In my words.\n\nAnd that is all."), (2, f2.as_str())];
    let said = refused(store.put_draft_from_session(id, blocks(AGENTS, &moved), Some(edit)));
    assert!(said.contains("“It happens every night.”"), "{said}");
}

/// The end of a code block looks the same in the finding and in the prose after it, so it does
/// not show where the finding ends.
#[test]
fn code_after_a_rewritten_finding_is_not_asked_for_in_it() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let closing = "Run this:\n\n```sh\nmake check\n```";
    let first = with_prose_after(BOTH[0].1, "Then:", BOTH[1].1, closing);
    store.put_draft_from_session(id, first, None).unwrap();
    let theirs = "In my words.\n\n```sh\nsend twice\n```";
    let decision = Decision {
        text: Some(theirs.to_string()),
        ..Decision::of(FindingDecision::Rewrite)
    };
    store
        .decide_finding(id, 2, &decision, Actor::Developer)
        .unwrap();
    let new_closing = closing.replace("Run this:", "Run this before the merge:");
    let body = store.get_draft(id).unwrap().body;
    let text = body.replace(closing, &new_closing);
    assert_ne!(text, body);
    store.save_edited_draft(id, typed(text), None).unwrap();
    let edit = store.draft_edit(id).unwrap().unwrap().version;
    let as_they_left_it = with_prose_after(BOTH[0].1, "Then:", theirs, &new_closing);
    store
        .put_draft_from_session(id, as_they_left_it, Some(edit))
        .unwrap();
}

// -- a line that takes the place of another one (DEV-1825, DEV-1818) ------------------

fn rewritten_to(store: &Store, id: i64, seq: i64, text: &str) {
    let decision = Decision {
        text: Some(text.to_string()),
        ..Decision::of(FindingDecision::Rewrite)
    };
    store
        .decide_finding(id, seq, &decision, Actor::Developer)
        .unwrap();
}

/// Save the draft in the editor with one text changed, and name the version.
fn change(store: &Store, id: i64, from: &str, to: &str) -> i64 {
    let body = store.get_draft(id).unwrap().body;
    let text = body.replacen(from, to, 1);
    assert_ne!(text, body);
    store.save_edited_draft(id, typed(text), None).unwrap();
    store.draft_edit(id).unwrap().unwrap().version
}

#[test]
fn a_line_of_a_rewrite_they_corrected_stays_in_the_finding() {
    for (words, from, to, rest) in [
        (REWRITTEN, REWRITTEN, "In my own words.", ""),
        (
            "In my words.\n\nAnd that is all.",
            "And that is all.",
            "And that is really all.",
            "In my words.",
        ),
        (
            "In my words.\n\n### How to see it\n\nSend it twice.",
            "Send it twice.",
            "Send it three times.",
            "In my words.\n\n### How to see it",
        ),
        // Upper and lower case do not make another word.
        (
            "In my words.\n\nAnd that is all.",
            "And that is all.",
            "That is all, and more.",
            "In my words.",
        ),
    ] {
        for sent_back in [false, true] {
            let (_dir, store) = temp_store();
            let id = a_review(&store);
            let first = with_prose_after(BOTH[0].1, "Then:", BOTH[1].1, CLOSING);
            store.put_draft_from_session(id, first, None).unwrap();
            rewritten_to(&store, id, 1, words);
            // Two saves, because the second one is compared with the draft before the first.
            change(&store, id, from, "Not quite right yet.");
            let edit = change(&store, id, "Not quite right yet.", to);
            if sent_back {
                send_back(&store, id);
            }
            let f1 = format!("The agent's.\n\n{rest}");
            let f2 = format!("{}\n\n{to}", BOTH[1].1);
            let moved = with_prose_after(f1.trim(), "Then:", &f2, CLOSING);
            let not_moved = |moved: NewDraft| {
                let said = refused(store.put_draft_from_session(id, moved, Some(edit)));
                assert!(
                    said.contains("The block about F1 lacks 1 line") && said.contains(to),
                    "{said}"
                );
            };
            not_moved(moved.clone());
            let theirs = words.replace(from, to);
            let as_they_left_it = with_prose_after(&theirs, "Then:", BOTH[1].1, CLOSING);
            store
                .put_draft_from_session(id, as_they_left_it, Some(edit))
                .unwrap();
            // Also in the draft after the one that had it in its place.
            not_moved(moved);
        }
    }
}

/// The last line of the finding and the line after it, both corrected at once.
#[test]
fn a_corrected_line_and_a_corrected_closing_line_each_keep_to_their_own_side() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let first = with_prose_after(BOTH[0].1, "Then:", BOTH[1].1, CLOSING);
    store.put_draft_from_session(id, first, None).unwrap();
    rewritten_to(&store, id, 2, REWRITTEN);
    let (mine, closing) = ("In my own words.", "Not checked: the email and the PDF.");
    change(&store, id, REWRITTEN, mine);
    let edit = change(&store, id, CLOSING, closing);
    let f1 = format!("{}\n\n{mine}", BOTH[0].1);
    let moved = with_prose_after(&f1, "Then:", "The agent's.", closing);
    let said = refused(store.put_draft_from_session(id, moved, Some(edit)));
    assert!(said.contains(mine) && !said.contains(closing), "{said}");
    let as_they_left_it = with_prose_after(BOTH[0].1, "Then:", mine, closing);
    store
        .put_draft_from_session(id, as_they_left_it, Some(edit))
        .unwrap();
}

#[test]
fn a_closing_line_they_changed_may_change_after_a_send_back() {
    let closing = "Not checked: the email and the PDF.";
    for new in ["Everything is checked now.", CLOSING] {
        let (_dir, store) = temp_store();
        let id = a_review(&store);
        let first = with_prose_after(BOTH[0].1, "Then:", BOTH[1].1, CLOSING);
        store.put_draft_from_session(id, first, None).unwrap();
        rewritten_to(&store, id, 2, REWRITTEN);
        let edit = change(&store, id, CLOSING, closing);
        let draft = |last: &str| with_prose_after(BOTH[0].1, "Then:", REWRITTEN, last);
        refused(store.put_draft_from_session(id, draft(new), Some(edit)));
        send_back(&store, id);
        store
            .put_draft_from_session(id, draft(new), Some(edit))
            .unwrap();
    }
}

/// Nothing says whether it is a part of the finding, so it stays, as before.
#[test]
fn a_line_they_added_after_a_rewrite_stays_after_a_send_back() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let first = with_prose_after(BOTH[0].1, "Then:", BOTH[1].1, CLOSING);
    store.put_draft_from_session(id, first, None).unwrap();
    rewritten_to(&store, id, 2, REWRITTEN);
    let more = "It happens every night.";
    let edit = change(&store, id, REWRITTEN, &format!("{REWRITTEN}\n\n{more}"));
    send_back(&store, id);
    let without = with_prose_after(BOTH[0].1, "Then:", REWRITTEN, CLOSING);
    let said = refused(store.put_draft_from_session(id, without, Some(edit)));
    assert!(said.contains(more), "{said}");
}

/// DEV-1826: a comment in a code block is no heading.
#[test]
fn a_comment_typed_into_the_code_of_a_rewrite_has_its_place() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    store
        .put_draft_from_session(id, blocks(AGENTS, BOTH), None)
        .unwrap();
    rewritten_to(
        &store,
        id,
        1,
        "In my words.\n\n```sh\nsend the mail twice\n```",
    );
    let more = "# as the customer does";
    let edit = change(
        &store,
        id,
        "send the mail twice",
        &format!("{more}\nsend the mail twice"),
    );
    let f2 = format!("{}\n\n```sh\n{more}\n```", BOTH[1].1);
    let moved = [
        (1, "In my words.\n\n```sh\nsend the mail twice\n```"),
        (2, f2.as_str()),
    ];
    let said = refused(store.put_draft_from_session(id, blocks(AGENTS, &moved), Some(edit)));
    assert!(said.contains(more), "{said}");
}

/// They took out the last line of the finding and changed the line after it.
#[test]
fn a_changed_closing_line_is_not_taken_for_the_last_line_of_the_finding() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let first = with_prose_after(BOTH[0].1, "Then:", BOTH[1].1, CLOSING);
    store.put_draft_from_session(id, first, None).unwrap();
    rewritten_to(&store, id, 2, "In my words.\n\nAnd that is all.");
    let closing = "Not checked: the email and the PDF.";
    let both = format!("And that is all.\n\n{CLOSING}");
    let edit = change(&store, id, &both, closing);
    let as_they_left_it = with_prose_after(BOTH[0].1, "Then:", REWRITTEN, closing);
    store
        .put_draft_from_session(id, as_they_left_it, Some(edit))
        .unwrap();
}

/// A new line that is not like the one that was there replaces nothing.
#[test]
fn a_new_line_where_the_last_one_was_may_stand_anywhere() {
    let code = "```sh\nsend it twice\n```";
    for (last, new) in [
        ("And that is all.", "Both can wait until Monday."),
        // Some of the same words, but fewer than half of the longer line.
        (
            "And that is all.",
            "That is something for the next release.",
        ),
        // Lines without any words are not alike.
        (code, "---"),
    ] {
        let (_dir, store) = temp_store();
        let id = a_review(&store);
        let first = with_prose_after(BOTH[0].1, "Then:", BOTH[1].1, CLOSING);
        store.put_draft_from_session(id, first, None).unwrap();
        rewritten_to(&store, id, 2, &format!("{REWRITTEN}\n\n{last}"));
        let edit = change(&store, id, last, new);
        let after = format!("{new}\n\n{CLOSING}");
        let as_they_left_it = with_prose_after(BOTH[0].1, "Then:", REWRITTEN, &after);
        store
            .put_draft_from_session(id, as_they_left_it, Some(edit))
            .unwrap();
    }
}

/// One line made of the last line of the finding and the line after it could belong to either.
#[test]
fn a_line_that_is_like_both_sides_may_stand_anywhere_and_stays() {
    for sent_back in [false, true] {
        let (_dir, store) = temp_store();
        let id = a_review(&store);
        let (last, closing) = ("Please add a test.", "Please add a note.");
        let first = with_prose_after(BOTH[0].1, "Then:", BOTH[1].1, closing);
        store.put_draft_from_session(id, first, None).unwrap();
        rewritten_to(&store, id, 2, &format!("{REWRITTEN}\n\n{last}"));
        let one = "Please add a test and a note.";
        let edit = change(&store, id, &format!("{last}\n\n{closing}"), one);
        if sent_back {
            send_back(&store, id);
        }
        let draft = |after: &str| with_prose_after(BOTH[0].1, "Then:", REWRITTEN, after);
        let said = refused(store.put_draft_from_session(id, draft("Done."), Some(edit)));
        assert!(said.contains(one), "{said}");
        store
            .put_draft_from_session(id, draft(one), Some(edit))
            .unwrap();
    }
}

/// What they do to the text after a rewritten finding never lets go of a line in it.
#[test]
fn a_changed_closing_line_lets_go_of_nothing_in_the_finding() {
    let words = "In my words.\n\nPlease add a test.";
    for (closing, from, to, lost) in [
        // The same line in the finding and after it.
        (
            "Please add a test.",
            "Please add a test.\n\nPlease add a test.",
            "Please add a test.\n\nPlease add two tests.",
            "Please add a test.",
        ),
        // The last line corrected, one more above it, and the closing line taken out.
        (
            CLOSING,
            "Please add a test.\n\nNot checked: the email.",
            "It happens every night.\n\nPlease add a good test.",
            "Please add a good test.",
        ),
        // A line added at the end, and the closing line taken out.
        (
            CLOSING,
            CLOSING,
            "It happens every night.",
            "It happens every night.",
        ),
    ] {
        let (_dir, store) = temp_store();
        let id = a_review(&store);
        let first = with_prose_after(BOTH[0].1, "Then:", BOTH[1].1, closing);
        store.put_draft_from_session(id, first, None).unwrap();
        rewritten_to(&store, id, 2, words);
        let edit = change(&store, id, from, to);
        send_back(&store, id);
        let left = format!("{words}\n\n{closing}").replace(from, to);
        let without = left.replacen(lost, "", 1);
        let without = without
            .replace("Please add two tests.", "")
            .trim()
            .to_string();
        let draft = with_prose_after(BOTH[0].1, "Then:", &without, "Done.");
        let said = refused(store.put_draft_from_session(id, draft, Some(edit)));
        assert!(said.contains(lost), "{said}");
    }
}

#[test]
fn a_corrected_line_keeps_its_place_when_they_edit_again() {
    for sent_back in [false, true] {
        let (_dir, store) = temp_store();
        let id = a_review(&store);
        let first = with_prose_after(BOTH[0].1, "Then:", BOTH[1].1, CLOSING);
        store.put_draft_from_session(id, first, None).unwrap();
        rewritten_to(&store, id, 1, REWRITTEN);
        let mine = "In my own words.";
        let edit = change(&store, id, REWRITTEN, mine);
        let taken_in = with_prose_after(mine, "Then:", BOTH[1].1, CLOSING);
        store
            .put_draft_from_session(id, taken_in, Some(edit))
            .unwrap();
        let closing = "Not checked: the email and the PDF.";
        let edit = change(&store, id, CLOSING, closing);
        if sent_back {
            send_back(&store, id);
        }
        let f2 = format!("{}\n\n{mine}", BOTH[1].1);
        let moved = with_prose_after("The agent's.", "Then:", &f2, closing);
        let said = refused(store.put_draft_from_session(id, moved, Some(edit)));
        assert!(said.contains("The block about F1 lacks 1 line"), "{said}");
        let as_they_left_it = with_prose_after(mine, "Then:", BOTH[1].1, closing);
        store
            .put_draft_from_session(id, as_they_left_it, Some(edit))
            .unwrap();
    }
}

/// The text between two rewritten findings is after the first one. Changing it lets go of
/// nothing in the second one, also when the same line stands in both places.
#[test]
fn text_after_one_rewritten_finding_lets_go_of_nothing_in_another() {
    let (old, new) = ("Please add a test.", "Please add a good test.");
    for (second, lost) in [
        // The line that was in between is a line of the second rewrite.
        (format!("{REWRITTEN}\n\n{old}"), old),
        // The new line in between was typed into the second finding as well.
        (REWRITTEN.to_string(), new),
    ] {
        let (_dir, store) = temp_store();
        let id = a_review(&store);
        let first = with_prose_after(BOTH[0].1, old, BOTH[1].1, CLOSING);
        store.put_draft_from_session(id, first, None).unwrap();
        rewritten_to(&store, id, 1, "Mine for one.");
        rewritten_to(&store, id, 2, &second);
        let mut left = second.clone();
        if lost == new {
            left = format!("{second}\n\n{new}");
            change(&store, id, &second, &left);
        }
        let edit = change(&store, id, old, new);
        send_back(&store, id);
        let without = left.replace(lost, "").trim().to_string();
        let draft =
            |between: &str, f2: &str| with_prose_after("Mine for one.", between, f2, CLOSING);
        let said = refused(store.put_draft_from_session(id, draft("Done.", &without), Some(edit)));
        assert!(said.contains(lost), "{said}");
        store
            .put_draft_from_session(id, draft("Done.", &left), Some(edit))
            .unwrap();
    }
}

/// They typed one new line in the middle of a rewritten finding and after it. The one in the
/// finding stays theirs.
#[test]
fn a_line_typed_in_a_finding_and_after_it_stays_in_the_finding() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let new = "Not checked: the email and the PDF.";
    let two = "The first line of mine.\n\nThe second line of mine.";
    let three = format!("The first line of mine.\n\n{new}\n\nThe second line of mine.");
    let draft = |f2: &str, last: &str| with_prose_after(BOTH[0].1, "Both matter.", f2, last);
    store
        .put_draft_from_session(id, draft(BOTH[1].1, CLOSING), None)
        .unwrap();
    rewritten_to(&store, id, 2, two);
    change(&store, id, two, &three);
    let edit = change(&store, id, CLOSING, new);
    send_back(&store, id);
    let said = refused(store.put_draft_from_session(id, draft(two, "Done."), Some(edit)));
    assert!(said.contains(new), "{said}");
    store
        .put_draft_from_session(id, draft(&three, "Done."), Some(edit))
        .unwrap();
}

/// They took a line out of the second finding, and corrected the same line in the text after
/// the first one. It stays out of the second finding.
#[test]
fn a_line_they_took_out_of_another_finding_stays_out() {
    let (_dir, store) = temp_store();
    let id = a_review(&store);
    let (old, new) = ("Please add a test.", "Please add a good test.");
    let draft = |f2: &str| with_prose_after("Mine for one.", "Done.", f2, CLOSING);
    let first = with_prose_after(BOTH[0].1, old, BOTH[1].1, CLOSING);
    store.put_draft_from_session(id, first, None).unwrap();
    rewritten_to(&store, id, 1, "Mine for one.");
    let with_it = format!("{REWRITTEN}\n\n{old}");
    rewritten_to(&store, id, 2, &with_it);
    change(&store, id, &with_it, REWRITTEN);
    let edit = change(&store, id, old, new);
    send_back(&store, id);
    let said = refused(store.put_draft_from_session(id, draft(&with_it), Some(edit)));
    assert!(said.contains(old), "{said}");
    store
        .put_draft_from_session(id, draft(REWRITTEN), Some(edit))
        .unwrap();
}
