//! What a build does with a store a newer one has been in, and with one a killed program left
//! half written — DEV-1643.

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use common::db_path;
use review_desk_store::{newest_version, NewReview, Store, StoreError};
use rusqlite::Connection;
use tempfile::TempDir;

/// Every file beside the store, whole.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().into_string().unwrap(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect()
}

fn copy_all(from: &Path, to: &Path) {
    for (name, bytes) in files(from) {
        std::fs::write(to.join(name), bytes).unwrap();
    }
}

fn a_review(pr: i64) -> NewReview {
    NewReview {
        repo: "acme/portal".to_string(),
        pr,
        head_sha: "c0ffee1".to_string(),
        round: 1,
        ..Default::default()
    }
}

fn set_version(conn: &Connection, version: i64) {
    conn.execute_batch(&format!("PRAGMA user_version = {version}"))
        .unwrap();
}

fn assert_refused(path: &Path) {
    match Store::open(path) {
        Err(error @ StoreError::FromTheFuture { .. }) => assert_eq!(
            error.to_string(),
            format!(
                "this store is version {}, and Review Desk {} reads up to {}. Nothing was \
                 changed. Update Review Desk.",
                newest_version() + 1,
                env!("CARGO_PKG_VERSION"),
                newest_version()
            )
        ),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_newer_store_is_refused_and_not_one_byte_changes() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    Store::open(&path).unwrap();
    set_version(&Connection::open(&path).unwrap(), newest_version() + 1);

    let before = files(dir.path());
    assert_refused(&path);
    assert!(files(dir.path()) == before);
}

/// SQLite empties a `-wal` into the store when the last connection closes, so opening it the
/// ordinary way and refusing afterwards would already have written.
#[test]
fn a_newer_store_with_a_wal_left_by_a_killed_program_is_not_changed_either() {
    let made = TempDir::new().unwrap();
    let path = db_path(&made);
    Store::open(&path).unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "journal_mode", "wal").unwrap();
    set_version(&conn, newest_version() + 1);

    // Copied while it is open, which is what a killed program leaves.
    let left = TempDir::new().unwrap();
    copy_all(made.path(), left.path());
    let _ = std::fs::remove_file(left.path().join(format!(
        "{}-shm",
        path.file_name().unwrap().to_str().unwrap()
    )));
    let mut before = files(left.path());
    assert!(before
        .iter()
        .any(|(name, bytes)| name.ends_with("-wal") && !bytes.is_empty()));

    assert_refused(&db_path(&left));
    let mut after = files(left.path());
    // SQLite's index of the `-wal`, which holds nothing of the store's.
    before.retain(|name, _| !name.ends_with("-shm"));
    after.retain(|name, _| !name.ends_with("-shm"));
    assert!(after == before, "the store or its -wal changed");
}

/// A store at `version` as a program killed in the middle of a write leaves it: some of the
/// write is in the file already, and the `-journal` says how to take it back.
fn cut_off_mid_write(version: i64) -> TempDir {
    let made = TempDir::new().unwrap();
    let path = db_path(&made);
    Store::open(&path)
        .unwrap()
        .create_review(a_review(1))
        .unwrap();
    let conn = Connection::open(&path).unwrap();
    set_version(&conn, version);
    let whole = std::fs::read(&path).unwrap();
    // A cache of one page, so the write reaches the file before it is committed.
    conn.execute_batch("PRAGMA cache_size = 1; BEGIN IMMEDIATE")
        .unwrap();
    conn.execute("UPDATE reviews SET repo = 'half/written'", [])
        .unwrap();
    conn.execute_batch("CREATE TABLE half_written (words TEXT)")
        .unwrap();
    for _ in 0..200 {
        conn.execute(
            "INSERT INTO half_written VALUES (hex(randomblob(2000)))",
            [],
        )
        .unwrap();
    }
    let left = TempDir::new().unwrap();
    copy_all(made.path(), left.path());
    let files = files(left.path());
    assert!(files.keys().any(|name| name.ends_with("-journal")));
    assert!(
        std::fs::read(db_path(&left)).unwrap() != whole,
        "nothing half written"
    );
    left
}

#[test]
fn a_write_that_was_cut_off_is_taken_back_when_the_version_is_known() {
    let left = cut_off_mid_write(newest_version());
    let store = Store::open(db_path(&left)).expect("it opens");
    assert_eq!(store.get_review(1).unwrap().repo, "acme/portal");
    let half: i64 = Connection::open(store.path())
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'half_written'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(half, 0);
}

#[test]
fn a_write_that_was_cut_off_in_a_newer_store_is_refused() {
    let left = cut_off_mid_write(newest_version() + 1);
    assert_refused(&db_path(&left));
}

#[test]
fn opening_a_store_of_this_version_writes_nothing() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    Store::open(&path)
        .unwrap()
        .create_review(a_review(1))
        .unwrap();
    let before = files(dir.path());
    let store = Store::open(&path).unwrap();
    store.get_review(1).unwrap();
    drop(store);
    assert!(files(dir.path()) == before);
}
