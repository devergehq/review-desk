//! Taking and releasing a review -- DEV-2002. Two processes at once are in the command line's
//! `taking.rs`; these are the rules one call at a time.

mod common;

use common::{db_path, posted, temp_store};
use review_desk_store::{
    newest_version, Caller, CallingMac, OutOfPlay, ReviewFacts, ReviewLinks, Store, StoreError,
    TakeOutcome, TakenReview,
};
use rusqlite::Connection;
use tempfile::TempDir;

const REPO: &str = "acme/portal";

fn never_joined(session: &str) -> Caller {
    Caller {
        session: Some(session.to_string()),
        ..Default::default()
    }
}

fn on(id: &str, name: &str, here: bool, session: &str) -> Caller {
    Caller {
        mac: Some(CallingMac {
            id: id.to_string(),
            name: name.to_string(),
            here,
            sign_off: false,
        }),
        session: Some(session.to_string()),
        ..Default::default()
    }
}

fn studio() -> Caller {
    on(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Studio",
        true,
        "s-a",
    )
}

fn laptop() -> Caller {
    on(
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "Laptop",
        false,
        "s-b",
    )
}

fn take(store: &Store, head: &str, caller: &Caller) -> Result<TakenReview, StoreError> {
    store.take_review_of(REPO, 7, head, caller, &ReviewFacts::default(), None)
}

/// Every row about reviews, to say that a call changed none.
fn rows(dir: &TempDir) -> Vec<String> {
    let conn = Connection::open(db_path(dir)).unwrap();
    ["reviews", "review_takings", "round_head_updates"]
        .iter()
        .flat_map(|table| {
            let mut read = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let columns = read.column_count();
            read.query_map([], |row| {
                (0..columns)
                    .map(|n| row.get::<_, rusqlite::types::Value>(n))
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .unwrap()
            .map(|row| format!("{table} {:?}", row.unwrap()))
            .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn a_review_that_is_not_on_the_desk_is_opened_and_taken() {
    let (_dir, store) = temp_store();
    let facts = ReviewFacts {
        title: Some("Retry deliveries".to_string()),
        ..Default::default()
    };
    let won = store
        .take_review_of(
            "Acme/Portal",
            7,
            "AAA1111",
            &laptop(),
            &facts,
            Some("L-1".to_string()),
        )
        .unwrap();

    assert_eq!(won.outcome, TakeOutcome::Taken);
    assert!(won.created);
    assert_eq!(
        (won.review.repo.as_str(), won.review.head_sha.as_str()),
        (REPO, "aaa1111")
    );
    assert_eq!(won.review.title.as_deref(), Some("Retry deliveries"));
    assert_eq!(won.review.ledger_id.as_deref(), Some("L-1"));
    assert_eq!(
        (won.taken.mac_name.as_str(), won.taken.same_mac),
        ("Laptop", true)
    );
}

#[test]
fn the_second_is_told_who_has_it_and_changes_nothing_not_even_the_head() {
    let (dir, store) = temp_store();
    take(&store, "aaa1111", &laptop()).unwrap();
    let before = rows(&dir);

    let facts = ReviewFacts {
        title: Some("mine".to_string()),
        ..Default::default()
    };
    // With the same commit, with a newer one, and by the review's id.
    for held in [
        store.take_review_of(REPO, 7, "aaa1111", &studio(), &facts, Some("L".into())),
        store.take_review_of(REPO, 7, "bbb2222", &studio(), &facts, Some("L".into())),
        store.take_review(1, &studio(), &facts, Some("L".into())),
    ] {
        let held = held.unwrap();
        assert_eq!(held.outcome, TakeOutcome::Held);
        assert_eq!(held.taken.mac_name, "Laptop");
        assert!(!held.taken.same_mac);
        assert_eq!(rows(&dir), before);
    }
}

#[test]
fn the_same_dispatcher_asking_again_takes_nothing_twice() {
    let (dir, store) = temp_store();
    let first = take(&store, "aaa1111", &laptop()).unwrap();
    let before = rows(&dir);
    let again = take(&store, "aaa1111", &laptop()).unwrap();

    assert_eq!(again.outcome, TakeOutcome::AlreadyYours);
    assert_eq!(again.taken, first.taken);
    assert_eq!(rows(&dir), before);
}

#[test]
fn another_session_on_the_same_mac_does_not_get_it_and_can_release_it() {
    let (_dir, store) = temp_store();
    take(&store, "aaa1111", &never_joined("s-1")).unwrap();
    let held = take(&store, "aaa1111", &never_joined("s-2")).unwrap();
    assert_eq!(held.outcome, TakeOutcome::Held);
    assert!(held.taken.same_mac);
    assert_eq!(held.taken.session.as_deref(), Some("s-1"));
    assert_eq!(held.taken.mac_name, "this Mac", "no other one is known");

    assert!(store
        .release_review(1, &never_joined("s-2"))
        .unwrap()
        .is_some());
    let now = take(&store, "aaa1111", &never_joined("s-2")).unwrap();
    assert_eq!(now.outcome, TakeOutcome::Taken);
}

#[test]
fn in_allele_the_workspace_says_who_it_is_and_the_session_does_not() {
    let (dir, store) = temp_store();
    let in_workspace = |workspace: &str, session: Option<&str>| Caller {
        project: Some("bakery".to_string()),
        workspace: Some(workspace.to_string()),
        session: session.map(str::to_string),
        ..laptop()
    };
    take(&store, "aaa1111", &in_workspace("9f2c1a7b", Some("s-1"))).unwrap();
    let before = rows(&dir);

    // `/clear` gives a new session, and a call may name none.
    for session in [Some("s-2"), None] {
        let again = take(&store, "aaa1111", &in_workspace("9f2c1a7b", session)).unwrap();
        assert_eq!(again.outcome, TakeOutcome::AlreadyYours, "{session:?}");
    }
    // Another workspace with the same session, the same workspace on another Mac, and an
    // agent outside Allele with the same session.
    let elsewhere = Caller {
        mac: studio().mac,
        ..in_workspace("9f2c1a7b", Some("s-1"))
    };
    let outside = on(
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "Laptop",
        false,
        "s-1",
    );
    for other in [in_workspace("0000aaaa", Some("s-1")), elsewhere, outside] {
        let held = take(&store, "aaa1111", &other).unwrap();
        assert_eq!(held.outcome, TakeOutcome::Held, "{other:?}");
        assert_eq!(held.taken.agent(), "bakery/9f2c1a7b");
    }
    assert_eq!(rows(&dir), before);
}

#[test]
fn a_push_keeps_it_taken_and_the_next_round_is_free() {
    let (_dir, store) = temp_store();
    let first = take(&store, "aaa1111", &laptop()).unwrap();
    store.open_review(REPO, 7, "bbb2222").unwrap();
    assert_eq!(
        take(&store, "bbb2222", &studio()).unwrap().outcome,
        TakeOutcome::Held
    );

    // A posted round stays taken: a late dispatcher with the same request starts nothing.
    posted(&store, first.review.id);
    assert_eq!(
        take(&store, "bbb2222", &studio()).unwrap().outcome,
        TakeOutcome::Held
    );

    let second = take(&store, "ccc3333", &studio()).unwrap();
    assert_eq!(second.outcome, TakeOutcome::Taken);
    assert_eq!(second.review.round, 2);
}

#[test]
fn a_commit_the_pull_request_has_moved_on_from_opens_no_round() {
    let (dir, store) = temp_store();
    let first = take(&store, "aaa1111", &laptop()).unwrap();
    store.open_review(REPO, 7, "bbb2222").unwrap();
    posted(&store, first.review.id);

    // `aaa1111` was the head before the push. A dispatcher that queued it is late.
    let before = rows(&dir);
    assert!(matches!(
        take(&store, "aaa1111", &studio()),
        Err(StoreError::OldHead { .. })
    ));
    assert_eq!(rows(&dir), before);

    // So is the commit, and the id, of an earlier round.
    store.open_review(REPO, 7, "ccc3333").unwrap();
    let before = rows(&dir);
    assert!(matches!(
        take(&store, "bbb2222", &studio()),
        Err(StoreError::OldHead { .. })
    ));
    assert!(matches!(
        store.take_review(first.review.id, &studio(), &ReviewFacts::default(), None),
        Err(StoreError::OldHead { .. })
    ));
    assert_eq!(rows(&dir), before);
}

#[test]
fn a_posted_review_that_nobody_took_is_not_started_again() {
    let (dir, store) = temp_store();
    let review = store.open_review(REPO, 7, "aaa1111").unwrap().review;
    posted(&store, review.id);
    let before = rows(&dir);
    assert!(matches!(
        take(&store, "aaa1111", &studio()),
        Err(StoreError::AlreadyPosted { review_id: 1 })
    ));
    let by_id = store.take_review(1, &studio(), &ReviewFacts::default(), None);
    assert!(matches!(by_id, Err(StoreError::AlreadyPosted { .. })));
    assert_eq!(rows(&dir), before);
    // A new commit is a round of its own.
    assert_eq!(take(&store, "bbb2222", &studio()).unwrap().review.round, 2);
}

#[test]
fn the_answer_says_when_somebody_is_at_work_on_it_already() {
    let (_dir, store) = temp_store();
    assert!(!take(&store, "aaa1111", &studio()).unwrap().started);

    let other = store.open_review(REPO, 8, "aaa1111").unwrap().review;
    store
        .set_review_links(
            other.id,
            ReviewLinks {
                session_id: Some("working-now".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let facts = ReviewFacts::default();
    let won = store
        .take_review(other.id, &studio(), &facts, None)
        .unwrap();
    assert_eq!((won.outcome, won.started), (TakeOutcome::Taken, true));
    assert_eq!(won.review.session_id.as_deref(), Some("working-now"));
    assert!(
        store
            .take_review(other.id, &laptop(), &facts, None)
            .unwrap()
            .started
    );
}

#[test]
fn a_commit_that_was_pushed_back_can_be_taken_after_it_is_opened() {
    let (_dir, store) = temp_store();
    store.open_review(REPO, 7, "aaa1111").unwrap();
    store.open_review(REPO, 7, "bbb2222").unwrap();
    let refused = take(&store, "aaa1111", &studio()).unwrap_err();
    assert!(refused
        .to_string()
        .contains("run `review open` with that commit first"));
    store.open_review(REPO, 7, "aaa1111").unwrap();
    assert_eq!(
        take(&store, "aaa1111", &studio()).unwrap().outcome,
        TakeOutcome::Taken
    );
}

/// It does not decide whether a pull request is worth a review: the dispatcher reads that.
#[test]
fn a_draft_pull_request_can_be_taken_and_the_answer_says_that_it_is_out_of_play() {
    let (_dir, store) = temp_store();
    store.open_review(REPO, 7, "aaa1111").unwrap();
    store
        .set_pr_out_of_play(REPO, 7, Some(OutOfPlay::Draft))
        .unwrap();
    let won = take(&store, "aaa1111", &studio()).unwrap();
    assert_eq!(won.outcome, TakeOutcome::Taken);
    assert!(won.review.out_of_play_at.is_some());
}

#[test]
fn only_the_mac_that_took_it_releases_it() {
    let (dir, store) = temp_store();
    take(&store, "aaa1111", &laptop()).unwrap();
    let before = rows(&dir);
    for other in [
        studio(),
        never_joined("s-b"),
        on(
            "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            "Laptop",
            false,
            "s-b",
        ),
    ] {
        let refused = store.release_review(1, &other);
        assert!(
            matches!(refused, Err(StoreError::TakenElsewhere { .. })),
            "{refused:?}"
        );
    }
    assert_eq!(rows(&dir), before);

    // Renamed, and with a new session: still the same Mac.
    let renamed = on(
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "Travel Mac",
        false,
        "s-later",
    );
    assert!(store.release_review(1, &renamed).unwrap().is_some());
    assert!(
        store.release_review(1, &renamed).unwrap().is_none(),
        "sent again"
    );
    assert_eq!(
        take(&store, "aaa1111", &studio()).unwrap().outcome,
        TakeOutcome::Taken
    );
}

#[test]
fn no_age_frees_a_review() {
    let (dir, store) = temp_store();
    take(&store, "aaa1111", &laptop()).unwrap();
    Connection::open(db_path(&dir))
        .unwrap()
        .execute("UPDATE review_takings SET taken_at = 1", [])
        .unwrap();
    let later = Store::open(db_path(&dir)).unwrap();
    assert_eq!(
        take(&later, "aaa1111", &studio()).unwrap().outcome,
        TakeOutcome::Held
    );
}

#[test]
fn the_developer_releases_what_the_page_drew_and_nothing_newer() {
    let (_dir, store) = temp_store();
    let drawn = take(&store, "aaa1111", &laptop()).unwrap().taken.id;
    store.release_review(1, &laptop()).unwrap();
    assert!(matches!(
        store.release_taking(1, drawn),
        Err(StoreError::ShownMoved { .. })
    ));

    let newer = take(&store, "aaa1111", &studio()).unwrap().taken.id;
    assert!(matches!(
        store.release_taking(1, drawn),
        Err(StoreError::ShownMoved { .. })
    ));
    assert!(
        store.taken(1, &studio()).unwrap().is_some(),
        "the newer one stands"
    );

    store.release_taking(1, newer).unwrap();
    assert!(store.taken(1, &studio()).unwrap().is_none());
}

#[test]
fn what_was_taken_before_the_macs_were_joined_keeps_its_mac_when_the_records_move() {
    let (_dir, store) = temp_store();
    take(&store, "aaa1111", &never_joined("s-a")).unwrap();
    let held = take(&store, "aaa1111", &laptop()).unwrap();
    assert_eq!(held.outcome, TakeOutcome::Held);
    assert_eq!(held.taken.mac_name, "the Mac with the records");

    // The same dispatcher, now that the app names its Mac.
    assert_eq!(
        take(&store, "aaa1111", &studio()).unwrap().outcome,
        TakeOutcome::AlreadyYours
    );
    assert_eq!(
        take(&store, "aaa1111", &laptop()).unwrap().taken.mac_name,
        "Studio"
    );

    // The records move to a new Mac, with a session of the same name to be sure.
    let new_studio = on(
        "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
        "New Studio",
        true,
        "s-a",
    );
    let held = take(&store, "aaa1111", &new_studio).unwrap();
    assert_eq!(
        (held.outcome, held.taken.same_mac),
        (TakeOutcome::Held, false)
    );
    assert_eq!(held.taken.mac_name, "Studio");
    let old_studio = on(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Studio",
        false,
        "s-a",
    );
    assert_eq!(
        take(&store, "aaa1111", &old_studio).unwrap().outcome,
        TakeOutcome::AlreadyYours
    );
}

#[test]
fn a_caller_without_a_session_and_a_dismissed_review_are_refused() {
    let (_dir, store) = temp_store();
    let nobody = Caller::default();
    assert!(matches!(
        take(&store, "aaa1111", &nobody),
        Err(StoreError::NoSession)
    ));
    assert!(
        store.list_reviews(REPO, 7).unwrap().is_empty(),
        "nothing was opened"
    );

    let review = store.open_review(REPO, 7, "aaa1111").unwrap().review;
    store.dismiss_review(review.id, "not mine").unwrap();
    for head in ["aaa1111", "bbb2222"] {
        assert!(matches!(
            take(&store, head, &studio()),
            Err(StoreError::DismissedReview { .. })
        ));
    }
}

#[test]
fn a_taken_review_is_not_deleted_from_under_its_holder() {
    let (_dir, store) = temp_store();
    take(&store, "aaa1111", &laptop()).unwrap();
    assert!(matches!(
        store.delete_review(1),
        Err(StoreError::ReviewTaken { .. })
    ));
    store.release_review(1, &laptop()).unwrap();
    store.delete_review(1).unwrap();
}

#[test]
fn the_database_itself_refuses_a_second_holder() {
    let (dir, store) = temp_store();
    take(&store, "aaa1111", &laptop()).unwrap();
    let second = Connection::open(db_path(&dir)).unwrap().execute(
        "INSERT INTO review_takings (review_id, session, taken_at) VALUES (1, 's', 1)",
        [],
    );
    assert!(second.unwrap_err().to_string().contains("UNIQUE"));
}

/// Everything in the file: the tables as they are declared, and every row in them.
fn everything(conn: &Connection) -> Vec<String> {
    let tables: Vec<(String, String)> = conn
        .prepare("SELECT name, coalesce(sql, '') FROM sqlite_master ORDER BY name")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let mut all = Vec::new();
    for (name, sql) in tables {
        all.push(format!("{name}: {sql}"));
        // `sqlite_sequence` stays behind after an AUTOINCREMENT table, and is empty.
        if !sql.starts_with("CREATE TABLE") {
            continue;
        }
        let mut read = conn.prepare(&format!("SELECT * FROM {name}")).unwrap();
        let columns = read.column_count();
        let rows = read
            .query_map([], |row| {
                (0..columns)
                    .map(|n| row.get::<_, rusqlite::types::Value>(n))
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .unwrap();
        all.extend(rows.map(|row| format!("{name} {:?}", row.unwrap())));
    }
    all.retain(|line| !line.starts_with("sqlite_sequence"));
    all
}

#[test]
fn the_migration_changes_no_row_and_its_undo_leaves_the_file_as_it_was() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    drop(Store::open_at_version(&path, 36).unwrap());
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "INSERT INTO reviews (id, repo, pr, head_sha, round, created_at)
             VALUES (1, 'acme/portal', 7, 'aaa1111', 1, 1000),
                    (2, 'acme/portal', 8, 'bbb2222', 1, 1001);
         INSERT INTO findings (review_id, seq, lens, severity, claim, disposition, created_at)
             VALUES (1, 1, 'correctness', 'nit', 'kept', 'in_draft', 1002);",
    )
    .unwrap();
    let before = everything(&conn);

    let store = Store::open_at_version(&path, 37).unwrap();
    assert_eq!(store.schema_version().unwrap(), 37);
    let after = everything(&conn);
    assert!(
        before.iter().all(|line| after.contains(line)),
        "a row changed"
    );
    drop(store);
    conn.execute_batch(
        "INSERT INTO review_takings (review_id, session, taken_at) VALUES (1, 's-1', 1003);",
    )
    .unwrap();

    // The undo, word for word from the migration's own comment.
    let sql = include_str!("../src/migrations.rs");
    let undo = sql
        .lines()
        .find_map(|line| line.strip_prefix("--   DROP TABLE review_takings;"))
        .expect("the migration says how it is undone");
    conn.execute_batch(&format!("DROP TABLE review_takings;{undo}"))
        .unwrap();
    assert_eq!(everything(&conn), before);
    // Read before the store is opened, which would take one that is too low up again.
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 36);
    assert_eq!(
        Store::open_at_version(&path, 36)
            .unwrap()
            .schema_version()
            .unwrap(),
        36
    );
    // And forward again.
    assert_eq!(
        Store::open(&path).unwrap().schema_version().unwrap(),
        newest_version()
    );
}
