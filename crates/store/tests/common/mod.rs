//! Test scaffolding.
//!
//! Every store in these tests lives in a `TempDir`. Nothing here ever touches
//! `~/.review-desk/review-desk.db`, and `default_path_is_never_used` asserts it.
//!
//! Each integration test file compiles this module into its own binary, so a helper
//! that one of them does not use is dead code there. That is what the allow is for.
#![allow(dead_code)]

use std::path::PathBuf;

use review_desk_store::Store;
use tempfile::TempDir;

/// A store in a fresh temporary directory, migrated to the newest version.
///
/// The `TempDir` is returned alongside it and must be kept alive; dropping it deletes
/// the database.
pub fn temp_store() -> (TempDir, Store) {
    let dir = TempDir::new().expect("temporary directory");
    let store = Store::open(db_path(&dir)).expect("open store");
    (dir, store)
}

/// The database path inside a temporary directory.
pub fn db_path(dir: &TempDir) -> PathBuf {
    dir.path().join("review-desk.db")
}

/// Record a round as posted: the one thing that makes the next commit a round of its own.
///
/// **Since DEV-962 a new commit on an unposted round moves that round's head**, so a test
/// that needs two rounds has to post the first — which is what a real pull request does
/// between them. Recorded the way a session records it, with the id of the review it posted;
/// Review Desk posts nothing itself, and `review link --github-review` is the one way the
/// command line says a review was posted at all.
pub fn posted(store: &Store, review_id: i64) {
    store
        .set_review_links(
            review_id,
            review_desk_store::ReviewLinks {
                github_review_id: Some(format!("gh-review-{review_id}")),
                ..Default::default()
            },
        )
        .expect("record the round as posted");
}

/// A review to create, with everything but the identity left out.
pub fn new_review(repo: &str, pr: i64, head: &str, round: i64) -> review_desk_store::NewReview {
    review_desk_store::NewReview {
        repo: repo.to_string(),
        pr,
        head_sha: head.to_string(),
        round,
        ..Default::default()
    }
}

/// What the dashboard would send back as shown for this review's draft — DEV-1346.
///
/// A draft that is not there reads as shown nothing, so a test about refusing it is still
/// refused for the reason it is about.
#[allow(dead_code)]
pub fn shown(store: &review_desk_store::Store, review_id: i64) -> review_desk_store::DraftShown {
    store
        .draft_shown(review_id)
        .unwrap_or_else(|_| review_desk_store::DraftShown {
            body_sha256: String::new(),
            threads_sha256: String::new(),
            draft_rev: 0,
        })
}

/// The hash of this review's brief as the dashboard would send it back, or nothing.
#[allow(dead_code)]
pub fn brief_shown(store: &review_desk_store::Store, review_id: i64) -> String {
    store.brief_sha256(review_id).unwrap_or_default()
}

/// Every row of every table, as text, for comparing a database with itself.
pub fn dump(path: &std::path::Path) -> String {
    let conn = rusqlite::Connection::open(path).expect("a read connection");
    let mut tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .expect("the table list")
        .query_map([], |row| row.get(0))
        .expect("the table names")
        .collect::<rusqlite::Result<Vec<String>>>()
        .expect("the table names");
    tables.retain(|name| !name.starts_with("sqlite_"));
    assert!(
        tables.len() > 5,
        "a dump of nothing proves nothing: {tables:?}"
    );

    let mut out = String::new();
    for table in tables {
        let mut statement = conn
            .prepare(&format!("SELECT * FROM \"{table}\""))
            .expect("select the table");
        let columns = statement.column_count();
        let rows = statement
            .query_map([], |row| {
                let mut line = String::new();
                for index in 0..columns {
                    line.push_str(&format!("{:?}|", row.get_ref(index)?));
                }
                Ok(line)
            })
            .expect("the rows")
            .collect::<rusqlite::Result<Vec<String>>>()
            .expect("the rows");
        out.push_str(&format!("{table}: {}\n", rows.join(" / ")));
    }
    out
}
