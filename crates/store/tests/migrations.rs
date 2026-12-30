//! What opening a database does: create, migrate, refuse.

mod common;

use common::{db_path, temp_store};
use review_desk_store::{
    newest_version, Actor, CriterionStatus, Decision, DescriptionLintStatus, DraftSectionKind,
    DraftStatus, FileCheck, FindingDecision, FindingHunk, HunkLine, HunkLineMarker,
    NewAcceptanceCriterion, NewDescriptionLintResult, NewDraft, NewFileChange, NewFinding,
    NewReviewSource, NewRoundCommit, NitTicketStatus, PrAssetsFolder, ReviewFacts, ReviewLayerName,
    ReviewLayerState, RoundStatus, Severity, SourceKind, Store, StoreError, Verification,
    WorkFilter,
};
use tempfile::TempDir;

#[test]
fn opening_an_absent_path_creates_the_database_at_the_newest_version() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    assert!(!path.exists(), "the database should not exist yet");

    let store = Store::open(&path).expect("open creates the database");

    assert!(path.exists(), "the database file was created");
    assert_eq!(
        store.schema_version().unwrap(),
        newest_version(),
        "a fresh database lands on the newest migration"
    );
    assert!(newest_version() > 0, "there is at least one migration");
}

#[test]
fn opening_creates_missing_parent_directories() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("nested").join("deeper").join("rd.db");

    let store = Store::open(&path).expect("open creates the directories");

    assert!(path.exists());
    assert_eq!(store.schema_version().unwrap(), newest_version());
}

#[test]
fn an_older_database_is_migrated_forward_and_keeps_its_rows() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    // **Version 2 is where the rows below belong**, and the database is migrated from
    // there all the way to the newest version rather than from one step back.
    //
    // It used to come from `newest_version() - 1`, which read as the stricter choice and
    // quietly stopped being one. The claims further down are about what each migration
    // does to rows that predate it — that migration 4's backfill gives a rule with no
    // `updated_at` the only honest answer there is, that migration 5 leaves an existing
    // brief requiring confirmation — and a backfill only runs on the step that
    // introduces it. Coming from one version back, migration 5's step was the only one
    // exercised and migration 4's backfill had already run before the row existed, so
    // the rule assertion was checking a default rather than a backfill.
    //
    // Coming from 2 exercises every migration from 3 onward, which is more than the
    // previous arrangement ever did, and every assertion below is then about a row that
    // really did predate the migration it is making a claim about.
    const FROM: i64 = 2;
    assert!(
        newest_version() > FROM,
        "this test needs a migration to come from"
    );

    // A database held deliberately at that version, with rows written the way the code
    // wrote them then — in its own SQL, not through today's typed functions. Those
    // select the columns the newest schema has, so a migration that adds one makes them
    // unable to speak an older schema at all. That is the store's rule, not a defect:
    // one way into the record, at one version.
    {
        let old = Store::open_at_version(&path, FROM).expect("open at the older version");
        assert_eq!(old.schema_version().unwrap(), FROM);
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO reviews (id, repo, pr, head_sha, round, created_at)
                 VALUES (1, 'devergehq/review-desk', 7, 'abc123', 1, 1000);
             INSERT INTO findings
                 (review_id, seq, lens, severity, claim, disposition, created_at)
                 VALUES (1, 1, 'correctness', 'should', 'the old claim', 'in_draft', 1001);
             INSERT INTO outcomes (review_id, finding_seq, kind, actor, occurred_at)
                 VALUES (1, 1, 'kept', 'developer', 1002);
             INSERT INTO briefs (review_id, problem, option_map, updated_at)
                 VALUES (1, 'the old problem', 'A or B, written as one string', 1003);
             INSERT INTO rules
                 (id, statement, prevents, scope, scope_repo, stage, created_at)
                 VALUES (4, 'the old rule', 'the old failure', 'repo',
                         'devergehq/review-desk', 'active', 1004);",
        )
        .expect("write rows under the old schema");
    }

    // Reopened without a cap, it migrates.
    let migrated = Store::open(&path).expect("reopen migrates");

    assert_eq!(
        migrated.schema_version().unwrap(),
        newest_version(),
        "the database was migrated to the newest version"
    );

    let review = migrated
        .get_review(1)
        .expect("the row written before the migration is still there");
    assert_eq!(review.repo, "devergehq/review-desk");
    assert_eq!(review.pr, 7);
    assert_eq!(review.head_sha, "abc123");
    assert_eq!(review.round, 1);
    assert_eq!(review.pr_state, None, "the new columns start empty");
    assert_eq!(review.pr_state_at, None);
    assert_eq!(review.harvested_at, None);

    let finding = migrated.get_finding(1, 1).expect("the finding survived");
    assert_eq!(finding.claim, "the old claim");
    assert_eq!(finding.github_comment_id, None);

    // Migration 7's columns on a finding that predates it. **A review from before the
    // migration reads as a first round**, which is what DEV-873 asks for: its rounds were
    // numbered independently, so a link inferred from a matching number would join two
    // findings with nothing to do with each other.
    assert_eq!(
        finding.round_status,
        RoundStatus::New,
        "a finding raised before anything could carry one was new in its round, which is          the only honest reading of it"
    );
    assert_eq!(
        finding.continues_review_id, None,
        "and it continues nothing"
    );
    assert_eq!(finding.round_status_by, None);
    assert_eq!(finding.round_status_checked, None);
    assert_eq!(finding.round_status_at, None);
    assert_eq!(finding.round_status_commit, None);
    assert_eq!(finding.introduced_by_commit, None);
    assert_eq!(finding.introduced_by_seq, None);
    assert_eq!(
        migrated
            .rounds_open(1, 1)
            .expect("the rounds it has been open"),
        1,
        "it is open, and this is its first round"
    );
    assert!(
        migrated
            .carryable(1)
            .expect("the carryable findings")
            .is_none(),
        "a first round has no earlier round to carry from"
    );
    assert!(
        migrated
            .list_round_commits(1)
            .expect("the round's commits")
            .is_empty(),
        "and nothing has been recorded about what changed before it"
    );

    let outcomes = migrated.list_outcomes(1).expect("the outcome survived");
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].kind.as_str(), "kept");
    assert_eq!(outcomes[0].harvest_key, None);

    // Migration 4's columns on rows that existed before it.
    assert_eq!(review.title, None, "the new columns start empty");
    assert_eq!(review.ticket_id, None);
    // Migration 16's column, on a review from before it. **Empty, and never guessed from
    // the id**: nothing can turn a ticket's id into its address, so a backfilled one would
    // be a link to somewhere nobody said.
    assert_eq!(review.ticket_url, None);
    assert_eq!(review.changed_lines, None);
    assert_eq!(review.not_checked, None);
    assert_eq!(
        review.nit_ticket_status,
        NitTicketStatus::NotRequested,
        "a review nobody has asked a ticket for has not asked for one, rather than \
         holding no answer at all"
    );
    assert_eq!(review.nit_ticket_id, None);
    assert_eq!(finding.rule_id, None, "an old finding cites no rule");

    let brief = migrated.get_brief(1).expect("the brief survived");
    assert_eq!(brief.problem, "the old problem");
    assert_eq!(
        brief.option_map.as_deref(),
        Some("A or B, written as one string"),
        "the superseded option map is kept: a migration must not destroy what a review \
         already wrote"
    );
    assert!(
        brief.options.is_empty(),
        "and it is not reinterpreted as options"
    );
    assert_eq!(brief.provenance, None);
    assert_eq!(brief.confirmed_by, None);
    assert!(
        brief.confirmation_required,
        "a brief written before migration 5 was written under a rule that said the \
         developer confirms it, and backfilling it to need no confirmation would \
         retroactively excuse a confirmation that was actually waited for"
    );
    assert_eq!(brief.confirmation_not_required_because, None);
    assert!(!brief.is_settled(), "so layer 2 is still the developer's");

    // Migration 6's columns on a finding that predates it. There is no backfill and
    // there could not be an honest one: a finding written before this existed said
    // nothing about the code it was about, which is not the same as having said there
    // was none.
    assert_eq!(finding.hunk, None, "an old finding carries no hunk");
    assert_eq!(finding.flagged_line, None);
    assert_eq!(finding.inline_comment, None);
    assert_eq!(finding.why_it_matters, None);
    assert_eq!(finding.proof, None);
    assert_eq!(finding.proof_note, None);
    assert_eq!(
        finding.verification,
        Verification::Unknown,
        "a finding written before the column existed said nothing about its method, \
         which is `unknown` and not `read_not_run`: defaulting to the latter would put \
         a claim about how the review was done on every row already in the database"
    );
    assert_eq!(finding.suggested_fix, None);
    assert!(finding.fix_references.is_empty());

    // And the fields are writable against the migrated database, not merely present in
    // it: the three tables migration 6 adds exist and take rows.
    let with_evidence = migrated
        .add_finding(
            1,
            NewFinding {
                lens: "correctness".to_string(),
                severity: Severity::Blocker,
                claim: "written after the migration".to_string(),
                hunk: Some(FindingHunk {
                    file: "src/lib.rs".to_string(),
                    start_line: 9,
                    lines: vec![HunkLine {
                        marker: HunkLineMarker::Added,
                        text: "    let x = 1;".to_string(),
                    }],
                }),
                flagged_line: Some(9),
                proof: Some("cargo test: 1 failed".to_string()),
                proof_note: Some("Run against a throwaway database.".to_string()),
                verification: Verification::Reproduced,
                fix_references: vec!["src/other.rs:4".to_string()],
                ..Default::default()
            },
        )
        .expect("a finding with a hunk can be written after the migration");
    assert_eq!(
        with_evidence.hunk.as_ref().map(|hunk| hunk.lines.len()),
        Some(1)
    );
    assert_eq!(with_evidence.verification, Verification::Reproduced);
    assert_eq!(
        with_evidence.proof_note.as_deref(),
        Some("Run against a throwaway database.")
    );
    assert_eq!(with_evidence.fix_references, ["src/other.rs:4"]);

    let rule = migrated.get_rule(4).expect("the rule survived");
    assert_eq!(rule.statement, "the old rule");
    assert_eq!(
        rule.updated_at, 1004,
        "a rule that existed before the column was added was last changed when it was \
         created, which is the only honest answer"
    );
    assert_eq!(rule.created_at, 1004);
    assert_eq!(rule.last_cited_at, None);
    assert_eq!(rule.review_again_at, None);
    assert_eq!(rule.why_proposed, None);
    assert_eq!(rule.note, None);

    // And the four tables migration 4 adds are usable against the migrated database,
    // not merely present in it.
    migrated
        .set_review_layer(1, 1, ReviewLayerState::Done, Some("passed"))
        .expect("a layer can be written after the migration");
    let layers = migrated.list_review_layers(1).expect("seven layers");
    assert_eq!(layers.len(), ReviewLayerName::COUNT as usize);
    assert_eq!(layers[0].state, ReviewLayerState::Done);
    assert_eq!(layers[6].state, ReviewLayerState::Pending);

    let draft = migrated
        .put_draft(1, NewDraft::ready("the body"))
        .expect("a draft can be written after the migration");
    assert_eq!(draft.status, DraftStatus::Ready);

    migrated
        .add_rule_exception(4, "accepted for the reporting tables")
        .expect("an exception can be written after the migration");

    migrated
        .confirm_brief(1, Actor::Developer, &common::brief_shown(&migrated, 1))
        .expect("the brief can be confirmed after the migration");

    // And migration 7's two tables are usable against the migrated database rather than
    // merely present in it.
    let commits = migrated
        .put_round_commits(
            1,
            &[NewRoundCommit {
                sha: "a41c9e2".to_string(),
                summary: "Send an idempotency key with each delivery".to_string(),
                committed_at: Some(2000),
                files: vec!["jobs/DeliverWebhook.php".to_string()],
            }],
        )
        .expect("a round's commits can be recorded after the migration");
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].files, ["jobs/DeliverWebhook.php"]);

    // And the one query migration 5 made answerable runs against the migrated database.
    // The brief is confirmed now and the draft above is `ready`, so the review is waiting
    // on the developer and nothing is waiting on an agent.
    let waiting = migrated
        .work_list(&WorkFilter::default())
        .expect("the work list can be read after the migration");
    assert!(
        waiting.is_empty(),
        "a review waiting on the developer is not an agent's work: {waiting:?}"
    );

    // Migration 6's four tables. A review written before it recorded none of this, and
    // what it reads back is four empty lists rather than a failure — which is what "a
    // review with none of it reads as it does today" means for a database that predates
    // the change entirely.
    let provenance = migrated
        .review_provenance(1)
        .expect("the provenance of a review written before migration 6");
    assert!(
        provenance.is_empty(),
        "a review from before migration 6 recorded none of it: {provenance:?}"
    );
    assert_eq!(
        provenance.description_lint_passes(),
        None,
        "and the description lint has not run, which is not the same as failing"
    );

    // Usable against the migrated database, not merely present in it.
    migrated
        .put_review_sources(
            1,
            vec![NewReviewSource {
                kind: SourceKind::Description,
                label: "The pull request description".to_string(),
                link: None,
                status: None,
                note: None,
            }],
        )
        .expect("a source can be written after the migration");
    migrated
        .put_file_changes(
            1,
            vec![NewFileChange {
                path: "src/old.rs".to_string(),
                summary: "the old change".to_string(),
                lines_added: 3,
                lines_removed: 0,
                checked: FileCheck::ReadInFull,
                how_checked: None,
            }],
        )
        .expect("a file entry can be written after the migration");
    migrated
        .put_acceptance_criteria(
            1,
            vec![NewAcceptanceCriterion {
                text: "the old thing is done".to_string(),
                status: CriterionStatus::NotMet,
                finding_seq: Some(1),
                file: None,
                line: None,
                note: None,
            }],
        )
        .expect("a criterion can point at the finding that survived the migration");
    migrated
        .put_description_lint(
            1,
            vec![NewDescriptionLintResult {
                label: "Description length".to_string(),
                status: DescriptionLintStatus::Pass,
                detail: Some("1,840 of 2,568 characters".to_string()),
            }],
        )
        .expect("a description lint result can be written after the migration");

    assert_eq!(
        migrated.findings_on_path(1, "src/old.rs").unwrap(),
        Vec::<i64>::new(),
        "the surviving finding names no file, so it is on no file's row"
    );
}

#[test]
fn migrating_is_forward_only_and_reopening_changes_nothing() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    let first = Store::open(&path).unwrap();
    let version = first.schema_version().unwrap();
    drop(first);

    let second = Store::open(&path).unwrap();
    assert_eq!(second.schema_version().unwrap(), version);

    // Asking for an older target does not roll anything back.
    let third = Store::open_at_version(&path, 1).unwrap();
    assert_eq!(
        third.schema_version().unwrap(),
        version,
        "a lower target leaves a newer database alone"
    );
}

#[test]
fn a_database_from_the_future_is_refused() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    Store::open(&path).unwrap();

    // Pretend a later build has been here.
    let future = newest_version() + 5;
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(&format!("PRAGMA user_version = {future}"))
            .unwrap();
    }

    match Store::open(&path) {
        Err(StoreError::FromTheFuture { found, known }) => {
            assert_eq!(found, future);
            assert_eq!(known, newest_version());
        }
        other => panic!("expected FromTheFuture, got {other:?}"),
    }
}

#[test]
fn foreign_keys_are_enforced_on_the_connection() {
    // SQLite leaves foreign keys off by default, which would make the store's parent
    // checks claims that nothing enforces.
    let (_dir, store) = temp_store();
    assert!(store.foreign_keys_enforced().unwrap());
}

#[test]
fn default_path_is_never_used_by_these_tests() {
    let (dir, store) = temp_store();
    let default = review_desk_store::default_db_path().expect("a home directory");

    assert!(store.path().starts_with(dir.path()));
    assert_ne!(store.path(), default.as_path());
}

#[test]
fn the_default_path_sits_under_the_home_directory() {
    let path = review_desk_store::default_db_path().expect("a home directory");
    assert!(path.ends_with("review-desk.db"));
    assert!(path.to_string_lossy().contains(".review-desk"));
}

#[test]
fn a_draft_written_before_the_composition_becomes_one_block_of_prose() {
    // **Migration 9's backfill, against a draft that really predates it.** Every draft on
    // the record was one block of markdown, and the honest reading of one is a single
    // prose block: nothing can say which characters are F1's without inferring it from the
    // text, which is the guessing the composition exists to stop. The visible consequence
    // is that the per-finding decisions refuse on such a draft — which this asserts too,
    // because it is the thing a page has to be able to say.
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    const FROM: i64 = 8;
    assert!(
        newest_version() > FROM,
        "this test needs the composition's migration to come from version 8"
    );

    {
        let old = Store::open_at_version(&path, FROM).expect("open at version 8");
        assert_eq!(old.schema_version().unwrap(), FROM);
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        // Written in its own SQL, as the paragraph above `an_older_database_…` explains:
        // today's typed functions speak the newest schema only. The body has no trailing
        // newline, which is what a draft written with `draft put --file` had.
        conn.execute_batch(
            "INSERT INTO reviews (id, repo, pr, head_sha, round, created_at)
                 VALUES (1, 'acme/portal', 412, '3f9c2ab', 1, 1000),
                        (2, 'acme/portal', 413, 'c7730bd', 1, 1000);
             INSERT INTO findings
                 (review_id, seq, lens, severity, claim, disposition, created_at)
                 VALUES (1, 1, 'correctness', 'blocker', 'a finding the body mentions',
                         'in_draft', 1001);
             INSERT INTO drafts (review_id, body, status, updated_at)
                 VALUES (1, 'The body, as one block.\n\n### Blocker · F1 · a finding',
                         'ready', 1002);
             INSERT INTO drafts (review_id, body, status, updated_at)
                 VALUES (2, '', 'drafting', 1003);",
        )
        .expect("write a draft under the old schema");
    }

    let migrated = Store::open(&path).expect("reopen migrates");
    assert_eq!(migrated.schema_version().unwrap(), newest_version());

    let sections = migrated.draft_sections(1).expect("the blocks");
    assert_eq!(sections.len(), 1, "one block, holding the whole body");
    assert_eq!(sections[0].kind, DraftSectionKind::Prose);
    assert_eq!(
        sections[0].text, "The body, as one block.\n\n### Blocker · F1 · a finding",
        "carried through character for character"
    );
    assert_eq!(sections[0].finding_seq, None);
    assert!(sections[0].posted);

    assert_eq!(
        migrated.get_draft(1).expect("the draft").body,
        "The body, as one block.\n\n### Blocker · F1 · a finding\n",
        "and the body is what that block composes to, which ends in one newline"
    );

    let refused = migrated
        .decide_finding(1, 1, &Decision::of(FindingDecision::Cut), Actor::Developer)
        .expect_err("a decision about a draft with no block for F1");
    assert_eq!(refused.code(), "no_draft_section");
    assert!(
        refused.to_string().contains("one block"),
        "the refusal has to say why: {refused}"
    );

    // A draft that held no body at all gets no block, and still composes to nothing.
    assert!(migrated.draft_sections(2).expect("the blocks").is_empty());
    assert_eq!(migrated.get_draft(2).expect("the draft").body, "");
}

/// What migration 14 does to a database recorded before it: nothing it has to apologise
/// for.
///
/// A source written at version 13 keeps its label and its link, and reads back with no
/// state and no note — which is the honest answer, since nothing recorded either. A step
/// written then has no facts, which is what makes the trail draw no card for it.
#[test]
fn a_source_written_before_the_two_reading_columns_keeps_its_label_and_gains_nulls() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    const FROM: i64 = 13;
    assert!(
        newest_version() > FROM,
        "this test needs migration 14 to come from"
    );

    {
        let old = Store::open_at_version(&path, FROM).expect("open at 13");
        assert_eq!(old.schema_version().unwrap(), FROM);
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO reviews (id, repo, pr, head_sha, round, created_at)
                 VALUES (1, 'acme/portal', 412, 'abc123', 1, 1000);
             INSERT INTO review_layers (review_id, number, state, detail, updated_at)
                 VALUES (1, 2, 'done', 'the whole note, printed in a narrow column', 1001);
             INSERT INTO review_sources (review_id, position, kind, label, link)
                 VALUES (1, 1, 'ticket', 'ABC-402 · the ticket as it was', NULL);",
        )
        .expect("write rows under the older schema");
    }

    let migrated = Store::open(&path).expect("reopen migrates");
    assert_eq!(migrated.schema_version().unwrap(), newest_version());

    let sources = migrated.list_review_sources(1).unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].label, "ABC-402 · the ticket as it was");
    assert_eq!(
        (sources[0].status.as_deref(), sources[0].note.as_deref()),
        (None, None),
        "nothing recorded either, so the table's cells are empty rather than invented"
    );

    let layer = migrated.get_review_layer(1, 2).unwrap();
    assert!(
        layer.facts.is_empty(),
        "a step recorded before the facts existed has none, and draws no card"
    );
}

/// What migration 15 does to a brief recorded before it: nothing it has to apologise for.
///
/// A part written at version 14 keeps its title and its summary and reads back with no one
/// line — which is the honest answer, because nothing wrote one. **The page has a different
/// rendering for that**, and it needs `None` rather than a copy of the summary in order to
/// choose it: a backfill here would leave nothing afterwards able to tell a one line a
/// session wrote from one the migration derived.
#[test]
fn a_part_written_before_the_one_line_column_keeps_its_summary_and_gains_a_null() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    const FROM: i64 = 14;
    assert!(
        newest_version() > FROM,
        "this test needs migration 15 to come from"
    );

    {
        let old = Store::open_at_version(&path, FROM).expect("open at 14");
        assert_eq!(old.schema_version().unwrap(), FROM);
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        // In its own SQL, for the reason the tests above give: today's typed functions
        // speak the newest schema, which is the one this is testing the absence of.
        conn.execute_batch(
            "INSERT INTO reviews (id, repo, pr, head_sha, round, created_at)
                 VALUES (1, 'acme/portal', 412, 'abc123', 1, 1000);
             INSERT INTO briefs (review_id, problem, updated_at)
                 VALUES (1, 'the problem, as it was written', 1001);
             INSERT INTO brief_parts (review_id, position, title, summary)
                 VALUES (1, 1, 'The queue worker',
                         'Sends a delivery and retries it, at the length a session writes.');
             INSERT INTO brief_part_files
                 (review_id, part, position, path, lines_added, lines_removed, in_diff)
                 VALUES (1, 1, 1, 'jobs/DeliverWebhook.php', 96, 31, 1);",
        )
        .expect("write a part under the older schema");
    }

    let migrated = Store::open(&path).expect("reopen migrates");
    assert_eq!(migrated.schema_version().unwrap(), newest_version());

    let brief = migrated.get_brief(1).expect("the brief");
    let parts = brief.parts;
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].title, "The queue worker");
    assert_eq!(
        parts[0].summary,
        "Sends a delivery and retries it, at the length a session writes."
    );
    assert_eq!(
        parts[0].one_line, None,
        "nothing wrote one, so the page cuts the summary rather than being handed a copy"
    );
}

/// A review written before the ticket's address existed keeps its id and gains a null.
///
/// **And the null is the answer, not a gap waiting to be filled from the id.** Nothing can
/// turn `ABC-231` into an address — the tracker and its workspace are the session's
/// knowledge, not the record's — so a backfill would be a link to somewhere nobody said.
/// The header draws the id as text for this review, which is migration 16's own rule.
#[test]
fn a_review_written_before_the_ticket_address_keeps_its_id_and_gains_a_null() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    const FROM: i64 = 15;
    assert!(
        newest_version() > FROM,
        "this test needs migration 16 to come from"
    );

    {
        let old = Store::open_at_version(&path, FROM).expect("open at 15");
        assert_eq!(old.schema_version().unwrap(), FROM);
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        // In its own SQL, for the reason the tests above give: today's typed functions
        // speak the newest schema, which is the one this is testing the absence of.
        conn.execute_batch(
            "INSERT INTO reviews (id, repo, pr, head_sha, round, ticket_id, created_at)
                 VALUES (1, 'acme/portal', 412, 'abc123', 1, 'ABC-231', 1000);",
        )
        .expect("write a review under the older schema");
    }

    let migrated = Store::open(&path).expect("reopen migrates");
    assert_eq!(migrated.schema_version().unwrap(), newest_version());

    let review = migrated.get_review(1).expect("the review survived");
    assert_eq!(review.ticket_id.as_deref(), Some("ABC-231"));
    assert_eq!(
        review.ticket_url, None,
        "nothing passed an address, and nothing derives one from the id"
    );
}

/// **A ticket id the old writer left blank becomes absent, which is what it means.**
///
/// `set_review_facts` wrote `COALESCE(?, ticket_id)` against whatever it was handed, so
/// `review open --ticket ""` from a shell whose variable was unset stored the empty string.
/// Two things followed for such a row: the API served `"ticket_id": ""`, which the
/// contract's `ForeignId` says cannot happen, and `--ticket-url` alone was refused against
/// it for having no id — blocking the two-call pattern the README documents.
///
/// So migration 16 normalises the data this code wrote, rather than only the writes made
/// after it. Trimmed, not just `= ''`: `' '` is the same nothing and is what a quoted
/// argument leaves.
#[test]
fn a_ticket_id_left_blank_by_the_old_writer_becomes_absent() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    const FROM: i64 = 15;
    assert!(newest_version() > FROM, "this test needs migration 16");

    {
        let old = Store::open_at_version(&path, FROM).expect("open at 15");
        assert_eq!(old.schema_version().unwrap(), FROM);
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO reviews (id, repo, pr, head_sha, round, ticket_id, created_at)
                 VALUES (1, 'acme/portal', 412, 'abc123', 1, '', 1000),
                        (2, 'acme/portal', 413, 'abc124', 1, '   ', 1000),
                        (3, 'acme/portal', 414, 'abc125', 1, 'ABC-231', 1000),
                        (4, 'acme/portal', 415, 'abc126', 1, 'DEV-860
', 1000);",
        )
        .expect("write four reviews under the older schema");
    }

    let migrated = Store::open(&path).expect("reopen migrates");

    assert_eq!(
        migrated.get_review(1).expect("the empty one").ticket_id,
        None,
        "an empty id is no id"
    );
    assert_eq!(
        migrated.get_review(2).expect("the blank one").ticket_id,
        None,
        "and so is one that is only whitespace"
    );
    assert_eq!(
        migrated
            .get_review(3)
            .expect("the real one")
            .ticket_id
            .as_deref(),
        Some("ABC-231"),
        "a real id is untouched"
    );

    // **The padded one, which is the dangerous half.** `--ticket "$(…)"` stored the command
    // substitution's newline, and a padded id is *non-blank* — so an address records against
    // it happily, and then a caller re-stating the same ticket has it normalised, compared
    // unequal to the stored `DEV-860\n`, and the address dropped as stale. Trimming here is
    // what makes "re-stating the same ticket changes nothing" true of these rows too.
    assert_eq!(
        migrated
            .get_review(4)
            .expect("the padded one")
            .ticket_id
            .as_deref(),
        Some("DEV-860"),
        "a padded id is trimmed to what it means"
    );

    let kept = migrated
        .set_review_facts(
            4,
            &ReviewFacts {
                ticket_url: Some("https://linear.app/deverge/issue/DEV-860".to_string()),
                ..Default::default()
            },
        )
        .expect("an address, against the id the migration repaired");
    let again = migrated
        .set_review_facts(
            4,
            &ReviewFacts {
                ticket_id: Some("DEV-860".to_string()),
                ..Default::default()
            },
        )
        .expect("re-state the same ticket");
    assert_eq!(
        again.ticket_url, kept.ticket_url,
        "re-stating the same ticket keeps the address it belongs to"
    );
}

/// **The four ids an empty string would now trap a review with.**
///
/// Released code wrote them with no non-blank check — `review link --session "$UNSET"`
/// stores `''` — and migration 17 changes what that empty string means. A `session_id` of
/// `''` is `is_some()`, so `review_is_claimed` reads the review as one somebody is working
/// on and its head never moves again; a `github_review_id` of `''` makes
/// `ReviewWork::started` true, so the review can never be deleted; `not_checked` claims it
/// the same way. Each is a row a developer cannot get out of, and normalising the writes
/// does not reach it.
///
/// Migration 16's argument for repairing `ticket_id`, applied to its own columns.
#[test]
fn ids_left_blank_by_the_old_writer_do_not_trap_a_review() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    const FROM: i64 = 16;
    assert!(newest_version() > FROM, "this test needs migration 17");

    {
        let old = Store::open_at_version(&path, FROM).expect("open at 16");
        assert_eq!(old.schema_version().unwrap(), FROM);
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        // Spaces, a tab and a trailing newline: what a shell substitution leaves behind,
        // and what SQLite's one-argument `TRIM` would not have taken.
        conn.execute_batch(
            "INSERT INTO reviews
                 (id, repo, pr, head_sha, round, session_id, ledger_id,
                  github_review_id, not_checked, created_at)
             VALUES (1, 'acme/portal', 777, 'abc123', 1, '', '  ', '', '', 1000),
                    (2, 'acme/portal', 778, 'abc124', 1, '\t', '', '
', '   ', 1000);",
        )
        .expect("write the rows a released build left");
    }

    let migrated = Store::open(&path).expect("reopen migrates");
    assert_eq!(migrated.schema_version().unwrap(), newest_version());

    for id in [1, 2] {
        let review = migrated.get_review(id).expect("the review survived");
        assert_eq!(review.session_id, None, "review {id}: an empty id is no id");
        assert_eq!(review.ledger_id, None, "review {id}");
        assert_eq!(review.github_review_id, None, "review {id}");
        assert_eq!(review.not_checked, None, "review {id}");

        // And the two things the empty strings were trapping it out of.
        assert!(
            !migrated.review_work(id).expect("what it holds").started(),
            "review {id} holds nothing, so it can be deleted"
        );
    }

    let moved = migrated
        .open_review("acme/portal", 777, "def456")
        .expect("the author pushed");
    assert!(
        !moved.created && moved.head_moved_from.as_deref() == Some("abc123"),
        "the request moves again rather than opening a second unstarted review"
    );
}

/// **A title the old writer left blank becomes absent, which is what it means.**
///
/// The fifth column written through the loose `COALESCE` path, and the one left out of
/// migration 17's first sweep because it changes none of that migration's rules. The
/// argument does not depend on the rules: `POST /reviews` fills a missing title from
/// GitHub only when the column is null, so a row holding `''` can never be given one, and
/// `review find` prints a dangling "— " for it for ever.
#[test]
fn a_title_left_blank_by_the_old_writer_becomes_absent() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    const FROM: i64 = 16;
    assert!(newest_version() > FROM, "this test needs migration 17");

    {
        let old = Store::open_at_version(&path, FROM).expect("open at 16");
        assert_eq!(old.schema_version().unwrap(), FROM);
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO reviews (id, repo, pr, head_sha, round, title, created_at)
                 VALUES (1, 'acme/portal', 412, 'abc123', 1, '', 1000),
                        (2, 'acme/portal', 413, 'abc124', 1, '  ', 1000),
                        (3, 'acme/portal', 414, 'abc125', 1, 'Retry deliveries', 1000);",
        )
        .expect("write the rows a released build left");
    }

    let migrated = Store::open(&path).expect("reopen migrates");
    assert_eq!(migrated.get_review(1).unwrap().title, None);
    assert_eq!(migrated.get_review(2).unwrap().title, None);
    assert_eq!(
        migrated.get_review(3).unwrap().title.as_deref(),
        Some("Retry deliveries"),
        "and a title somebody wrote is left exactly as it was"
    );
}

/// **A finding written before the commit column is not given a commit it never had.**
///
/// DEV-978's fourth criterion, and the one a backfill would quietly break. The tempting
/// repair is `line_sha = reviews.head_sha` for a review whose head has never moved — and
/// it is wrong for the same reason the column is not defaulted at the write: the head is
/// where the review *is*, not where a line was counted, and a session reads for minutes
/// while the author pushes. A derived value here would be indistinguishable afterwards
/// from one a session actually measured, on exactly the long-running multi-round pull
/// requests this feature exists for.
///
/// So the row says it does not know, its link is composed from the review's head exactly
/// as it was before, and the page says the commit was not recorded rather than calling the
/// line unmeasured — the line was measured, and what is missing is which commit on.
#[test]
fn a_finding_from_before_the_migration_has_no_measured_commit() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    const FROM: i64 = 19;
    assert!(newest_version() > FROM, "this test needs the commit column");

    {
        let old = Store::open_at_version(&path, FROM).expect("open at 19");
        assert_eq!(old.schema_version().unwrap(), FROM);
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO reviews (id, repo, pr, head_sha, round, created_at)
                 VALUES (1, 'acme/portal', 412, 'a1b2c3d', 1, 1000);
             INSERT INTO findings
                 (review_id, seq, lens, severity, file, line, claim, disposition,
                  round_status, created_at)
             VALUES (1, 1, 'correctness', 'blocker', 'app/Export.php', 40,
                     'the export is unbounded', 'in_draft', 'new', 1000);",
        )
        .expect("write the row a released build left");
    }

    let migrated = Store::open(&path).expect("reopen migrates");
    assert_eq!(migrated.schema_version().unwrap(), newest_version());

    let finding = migrated.get_finding(1, 1).expect("the finding survived");
    assert_eq!(
        finding.line,
        Some(40),
        "the line it was written with is untouched"
    );
    assert_eq!(
        finding.line_sha, None,
        "and nothing invents the commit it was counted on. `a1b2c3d` is where the review \
         is, which is not the same claim"
    );
}

/// **A database written before `review_requests` gains the table and keeps its reviews.**
///
/// Migration 21 is the first here that adds a table rather than a column, so what there is
/// to prove is the other way round from the four tests above: nothing is backfilled and
/// nothing can be, because a review request is a fact only GitHub holds — a released build
/// could not have recorded one. What a machine upgrading has to get is an empty table it
/// can write to, with every review it already held still there.
#[test]
fn a_database_from_before_review_requests_gains_the_table_and_keeps_its_reviews() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    const FROM: i64 = 20;
    assert!(
        newest_version() > FROM,
        "this test needs the requests table"
    );

    {
        let old = Store::open_at_version(&path, FROM).expect("open at 20");
        assert_eq!(old.schema_version().unwrap(), FROM);
        let conn = rusqlite::Connection::open(&path).unwrap();
        assert!(
            conn.execute_batch("SELECT 1 FROM review_requests").is_err(),
            "the table is what this migration adds, so it cannot be there yet"
        );
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO reviews (id, repo, pr, head_sha, round, created_at)
                 VALUES (1, 'acme/portal', 412, 'a1b2c3d', 1, 1000);",
        )
        .expect("write the row a released build left");
    }

    let migrated = Store::open(&path).expect("reopen migrates");
    assert_eq!(migrated.schema_version().unwrap(), newest_version());
    assert_eq!(
        migrated.list_reviews("acme/portal", 412).unwrap().len(),
        1,
        "the review it already held is untouched"
    );
    assert!(
        migrated.open_review_requests().unwrap().is_empty(),
        "and it holds no requests, because nothing could have recorded one"
    );

    // And the table takes one, which is the half an empty read cannot prove.
    let recorded = migrated
        .record_review_request("acme/portal", 901, 1_760_000_000, false)
        .expect("the table is there and writable");
    assert_eq!(recorded.pr, 901);
    assert_eq!(migrated.open_review_requests().unwrap().len(), 1);

    // **And the CHECK the migration carries is enforced**, which a `CREATE TABLE` can do
    // and an `ALTER TABLE ... ADD COLUMN` cannot — migrations 17, 19 and 20 each say so
    // about their own missing one. Written against the connection rather than through the
    // store, because the store refuses it first and this is about the record's own floor.
    let conn = rusqlite::Connection::open(&path).unwrap();
    assert!(
        conn.execute_batch(
            "INSERT INTO review_requests (repo, pr, requested_at, created_at, updated_at)
                 VALUES ('acme/portal', 902, 0, 1000, 1000);"
        )
        .is_err(),
        "the epoch is not a moment GitHub asked for a review"
    );
}

/// What migration 34 does to the drafts that are there: each becomes its own version 1, with its
/// blocks in order, and no row that was there changes.
#[test]
fn a_draft_written_before_versions_were_kept_is_its_own_first_version() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    drop(Store::open_at_version(&path, 33).expect("open at version 33"));
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO reviews (id, repo, pr, head_sha, round, created_at)
                 VALUES (1, 'acme/portal', 412, '3f9c2ab', 1, 1000),
                        (2, 'acme/portal', 413, 'c7730bd', 1, 1000);
             INSERT INTO drafts (review_id, body, status, updated_at)
                 VALUES (1, 'Two \"blocks\".', 'ready', 1002), (2, '', 'drafting', 1003);
             INSERT INTO draft_sections (review_id, position, kind, text, agent_text)
                 VALUES (1, 2, 'prose', 'second — \u{fc}', 'second'),
                        (1, 1, 'prose', 'first', 'first');
             INSERT INTO reviews (id, repo, pr, head_sha, round, created_at)
                 VALUES (3, 'acme/portal', 414, 'e41b0aa', 1, 1000);
             INSERT INTO drafts (review_id, body, status, updated_at)
                 VALUES (3, 'With findings.', 'ready', 1004);
             INSERT INTO findings
                 (review_id, seq, lens, severity, claim, disposition, round_status, created_at)
                 VALUES (3, 1, 'risk', 'should', 'Open.', 'in_draft', 'new', 1000),
                        (3, 2, 'risk', 'should', 'Still open.', 'in_draft', 'still_open', 1000),
                        (3, 3, 'risk', 'should', 'Held back.', 'held_back', 'new', 1000),
                        (3, 4, 'risk', 'should', 'Fixed.', 'in_draft', 'fixed', 1000);
             INSERT INTO draft_sections (review_id, position, kind, finding_seq, title, agent_title, text, agent_text)
                 VALUES (3, 1, 'finding', 1, 'One', 'One', 'a', 'a'),
                        (3, 2, 'finding', 2, 'Two', 'Two', 'b', 'b'),
                        (3, 3, 'finding', 3, 'Three', 'Three', 'c', 'c'),
                        (3, 4, 'finding', 4, 'Four', 'Four', 'd', 'd');",
        )
        .unwrap();

    let store = Store::open(&path).expect("reopen migrates");
    // A block says whether its finding posted, as a version written today does.
    let posted: Vec<bool> = store.draft_versions(3).unwrap()[0]
        .sections
        .iter()
        .map(|block| block.posted)
        .collect();
    assert_eq!(posted, [true, true, false, false]);
    let kept = store.draft_versions(1).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].version, 1);
    assert_eq!(kept[0].body, "Two \"blocks\".");
    assert_eq!(kept[0].written_by, None);
    assert_eq!(kept[0].written_at, 1002);
    let texts: Vec<&str> = kept[0]
        .sections
        .iter()
        .map(|one| one.text.as_str())
        .collect();
    assert_eq!(texts, ["first", "second — \u{fc}"]);
    assert!(store.draft_versions(2).unwrap()[0].sections.is_empty());
    assert_eq!(store.draft_edit(1).unwrap(), None);
}

/// Migration 35 makes `repository_settings` again to let a repository take links. What a
/// machine upgrading has to keep is the style each repository was already given.
#[test]
fn a_repository_keeps_its_folder_style_when_links_become_a_style() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    const FROM: i64 = 34;
    {
        let old = Store::open_at_version(&path, FROM).expect("open at 34");
        assert_eq!(old.schema_version().unwrap(), FROM);
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(
                "INSERT INTO repository_settings (repo, pr_assets_folder, updated_at)
                     VALUES ('Acme/Portal', 'ticket', 1002), ('acme/portal', 'pr', 1000),
                            ('acme/site', 'pr', 1001);",
            )
            .expect("write the rows a released build left");
    }

    let migrated = Store::open(&path).expect("reopen migrates");
    let style = |repo| migrated.pr_assets_folder(repo).unwrap();
    assert_eq!(
        style("acme/portal"),
        PrAssetsFolder::Ticket,
        "found in any case, and the one set last stands"
    );
    assert_eq!(style("acme/site"), PrAssetsFolder::Pr);

    migrated
        .set_pr_assets_folder("acme/site", PrAssetsFolder::Link)
        .expect("the record takes the new style");
    assert_eq!(style("acme/site"), PrAssetsFolder::Link);
    let conn = rusqlite::Connection::open(&path).unwrap();
    assert!(
        conn.execute_batch("UPDATE repository_settings SET pr_assets_folder = 'jira'")
            .is_err(),
        "a style nobody knows is still refused by the record itself"
    );
}

/// Step 36 rebuilds `drafts` and `posted_tags` (DEV-2124). Every row stays as it was, the
/// revision still counts, and a draft from before it does not go out without a sign-off.
#[test]
fn drafts_and_posts_survive_the_step_for_self_reviews() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    drop(Store::open_at_version(&path, 35).expect("open before the step"));
    let rows = |what: &str| -> Vec<String> {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let mut statement = conn.prepare(what).unwrap();
        let found = statement
            .query_map([], |row| {
                (0..row.as_ref().column_count())
                    .map(|at| {
                        row.get::<_, rusqlite::types::Value>(at)
                            .map(|v| format!("{v:?}"))
                    })
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map(|cells| cells.join("|"))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        found
    };
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys = ON;
             INSERT INTO reviews (id, repo, pr, head_sha, round, created_at) VALUES
                 (1, 'acme/portal', 1, 'abc1234', 1, 1), (2, 'acme/portal', 2, 'abc1234', 1, 1),
                 (3, 'acme/portal', 3, 'abc1234', 1, 1);
             INSERT INTO findings (review_id, seq, claim, lens, severity, disposition, created_at)
                 VALUES (3, 4, 'claim', 'lens', 'should', 'in_draft', 1);
             INSERT INTO drafts (review_id, body, status, updated_at) VALUES (1, 'open', 'ready', 5);
             -- Every old column is filled in the third, each with a value of its own.
             INSERT INTO drafts (review_id, body, status, event, approved_at, approved_by,
                 sent_back_note, sent_back_at, posted_at, lint_passes, lint_visible_words,
                 lint_word_budget, lint_findings_in_body, lint_findings_expected,
                 lint_raised_before_on_pr, lint_errors, lint_checked_at, updated_at,
                 signoff_withdrawn_at, signoff_withdrawn_head, rev, approved_body_sha256,
                 approved_threads_sha256, approved_rev, user_edit) VALUES
                 (2, 'signed', 'approved', 'approve', 6, 'developer', NULL, NULL, NULL, 0, 21,
                  22, 23, 24, 25, NULL, 26, 27, NULL, NULL, 28, 'body2', 'threads2', 29, NULL),
                 (3, 'up', 'posted', 'request_changes', 31, 'developer', 'note', 32, 33, 1, 34,
                  35, 36, 37, 38, 'errors', 39, 40, 41, 'head', 42, 'body3', 'threads3', 143,
                  'edit');
             INSERT INTO draft_sections (review_id, position, kind, finding_seq, title, text,
                                         agent_title, agent_text) VALUES
                 (1, 1, 'prose', NULL, NULL, 'open', NULL, 'open too'),
                 (3, 5, 'finding', 4, 'title', 'up', 'title before', 'up before');
             INSERT INTO posted_tags (id, review_id, github_review_id, status, salt, statement,
                 statement_hmac, line_hmac, go_ahead_line, go_ahead_at, session_id, basis,
                 install_id, created_at, posted_at, failure) VALUES
                 (51, 3, '9', 'posted', zeroblob(32), '{}', printf('%064d', 1),
                  printf('%064d', 2), 'go', 52, 's', 'typed', 'i', 53, 54, NULL),
                 (55, 2, NULL, 'failed', randomblob(32), '{\"a\":1}', printf('%064d', 3), NULL,
                  NULL, NULL, 's2', 'desk', 'i2', 56, NULL, 'refused');",
        )
        .expect("write rows under the old schema");

    // **Every old column of every table**, from the schema before the step, by its name.
    let columns: Vec<(String, String)> = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let mut statement = conn
            .prepare(
                "SELECT m.name, c.name FROM sqlite_master m JOIN pragma_table_info(m.name) c
                  WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%' ORDER BY m.name, c.cid",
            )
            .unwrap();
        let found = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        found
    };
    let every_value = || -> Vec<(String, Vec<String>)> {
        let mut tables: Vec<&String> = columns.iter().map(|(table, _)| table).collect();
        tables.dedup();
        tables
            .into_iter()
            .map(|table| {
                let of_it: Vec<String> = columns
                    .iter()
                    .filter(|(of, _)| of == table)
                    .map(|(_, column)| format!("\"{column}\""))
                    .collect();
                let list = of_it.join(", ");
                let read = format!("SELECT {list} FROM \"{table}\" ORDER BY {list}");
                (table.clone(), rows(&read))
            })
            .collect()
    };
    // A column that is empty everywhere, or like its neighbour, would prove nothing.
    for (table, but) in [
        ("drafts", ""),
        ("draft_sections", ""),
        ("posted_tags", "failure"),
    ] {
        let names: Vec<&String> = columns
            .iter()
            .filter(|(of, column)| of == table && column != but)
            .map(|(_, column)| column)
            .collect();
        assert!(names.len() > 7, "{table}: {names:?}");
        let conn = rusqlite::Connection::open(&path).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for name in &names {
            let read = format!("SELECT quote({name}) FROM {table} WHERE review_id = 3");
            let value: String = conn.query_row(&read, [], |row| row.get(0)).unwrap();
            assert_ne!(value, "NULL", "{table}.{name} is empty");
            assert!(seen.insert(value), "{table}.{name} is like another column");
        }
    }
    let schema = "SELECT type, name FROM sqlite_master ORDER BY type, name";

    // The step counts and checks its rows before it is kept. Every table that refers to one it
    // makes again has to be among those, read from the schema and not from memory.
    let step = review_desk_store::migrations::MIGRATIONS
        .iter()
        .find(|migration| migration.version == 36)
        .unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let mut referring = conn
        .prepare(
            "SELECT DISTINCT m.name FROM sqlite_master m JOIN pragma_foreign_key_list(m.name) f
              WHERE m.type = 'table' AND f.\"table\" IN ('drafts', 'posted_tags')",
        )
        .unwrap();
    let referring: Vec<String> = referring
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!referring.is_empty(), "the look at the schema finds none");
    for table in referring {
        let counted = format!("WHERE rows_of = '{table}';");
        assert!(step.sql.contains(&counted), "step 36 forgets {table}");
    }

    let before = (every_value(), rows(schema));

    // This step alone: a later one adds tables.
    drop(Store::open_at_version(&path, 36).expect("the step runs"));
    assert_eq!((every_value(), rows(schema)), before);
    let store = Store::open(&path).expect("and the later ones");
    assert!(rows("PRAGMA foreign_key_check").is_empty());

    let conn = rusqlite::Connection::open(&path).unwrap();
    let rev = store.get_draft(1).unwrap().rev;
    conn.execute("UPDATE drafts SET body = 'other' WHERE review_id = 1", [])
        .unwrap();
    assert!(
        store.get_draft(1).unwrap().rev > rev,
        "the triggers are back"
    );

    // The record itself refuses a self-review that is anything but a comment, and a posted
    // draft that says neither who approved it nor that nobody did.
    for set in [
        "status = 'posted', event = 'approve', self_review = 1",
        "status = 'posted', event = 'comment'",
        "self_review = 1",
    ] {
        conn.execute(&format!("UPDATE drafts SET {set} WHERE review_id = 1"), [])
            .expect_err(set);
    }

    let refused = store
        .begin_post(
            1,
            &review_desk_store::PostRequest {
                session_id: "s".to_string(),
                go_ahead_line: None,
                go_ahead_at: None,
                basis: review_desk_store::PostBasis::Desk,
                own_pull_request: true,
            },
        )
        .unwrap_err();
    assert_eq!(refused.code(), "self_review_stopped", "{refused}");
}
