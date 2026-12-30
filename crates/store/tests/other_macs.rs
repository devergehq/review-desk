//! What the record keeps about sessions, messages and evidence from other Macs -- DEV-2001.

mod common;

use std::fs;
use std::path::Path;

use common::{db_path, new_review, temp_store};
use review_desk_store::{
    newest_version, Caller, Clock, EvidenceFile, EvidenceFileState, GatherOutcome, NewEvidenceRun,
    NoticeEnd, ReviewLayerName, ReviewLinks, Store, HANDOVER_AGAIN_AFTER_SECS,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use tempfile::TempDir;

const DESKTOP: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LAPTOP: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const RUN_1: &str = include_str!("fixtures/evidence/synthetic.run-1.evidence.json");
const HEAD_1: &str = "9803f33";

fn caller(id: &str, name: &str, sign_off: bool) -> Caller {
    let object =
        json!({"format":1,"mac":id,"mac_name":name,"here":id == DESKTOP,"sign_off":sign_off});
    Caller::of_this_request(Some(&object.to_string()), None).unwrap()
}

fn desktop() -> Caller {
    caller(DESKTOP, "Desktop", true)
}

fn laptop() -> Caller {
    caller(LAPTOP, "Laptop", false)
}

fn link(store: &Store, id: i64, session: Option<&str>, mac: Option<&str>) {
    store
        .set_review_links(
            id,
            ReviewLinks {
                session_id: session.map(str::to_string),
                session_mac: mac.map(str::to_string),
                ledger_id: Some("ledger".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
}

fn on(store: &Store, id: i64) -> Option<String> {
    store.session_mac(id).unwrap().map(|mac| mac.name)
}

/// Every table and every row, as text.
fn everything(conn: &Connection) -> Vec<String> {
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut lines = vec![];
    for name in names {
        let mut read = conn.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
        let columns: Vec<String> = read.column_names().map(str::to_string).collect();
        lines.push(format!("{name}: {columns:?}"));
        let rows = read
            .query_map([], |row| {
                (0..columns.len())
                    .map(|i| row.get::<_, rusqlite::types::Value>(i))
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap();
        for row in rows {
            lines.push(format!("{name} {:?}", row.unwrap()));
        }
    }
    lines
}

#[test]
fn the_migration_changes_no_row_and_its_undo_leaves_the_file_as_it_was() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    drop(Store::open_at_version(&path, 37).unwrap());
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "INSERT INTO reviews (id, repo, pr, head_sha, round, created_at, session_id)
             VALUES (1, 'acme/portal', 7, 'aaa1111', 1, 1000, 'an-old-session');
         INSERT INTO review_messages (review_id, seq, step, author, kind, body, created_at, tab)
             VALUES (1, 1, 'draft', 'developer', 'ask', 'Why?', 1001, 'draft');",
    )
    .unwrap();
    let before = everything(&conn);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), newest_version());
    assert_eq!(on(&store, 1), None, "no Mac was ever joined");
    // One of everything that the undo loses.
    store.note_mac(&desktop()).unwrap();
    store.note_mac(&laptop()).unwrap();
    store
        .ask_session_from(1, ReviewLayerName::Draft, None, "And?", &laptop())
        .unwrap();
    link(&store, 1, Some("s-1"), Some(LAPTOP));
    let question = store.messages_to_hand_over().unwrap().remove(0);
    store.notice_for(&question, LAPTOP, "a text").unwrap();
    drop(store);

    let undo = include_str!("../src/migrations.rs")
        .lines()
        .find_map(|line| line.strip_prefix("--   DROP TABLE notices;"))
        .expect("the migration says how it is undone");
    conn.execute_batch(&format!("DROP TABLE notices;{undo}"))
        .unwrap();
    // What the test wrote itself goes too, and nothing else differs.
    conn.execute_batch(
        "DELETE FROM review_messages WHERE seq = 2; DELETE FROM macs;
         UPDATE reviews SET session_id = 'an-old-session', ledger_id = NULL,
                            last_activity_at = NULL;",
    )
    .unwrap();
    let after = everything(&conn);
    for (was, is) in before.iter().zip(&after) {
        assert_eq!(was, is);
    }
    assert_eq!(before.len(), after.len());
    assert_eq!(
        Store::open(&path).unwrap().schema_version().unwrap(),
        newest_version(),
        "and forward again"
    );
}

#[test]
fn a_session_is_on_the_mac_it_was_linked_from() {
    let (_dir, store) = temp_store();
    let id = store
        .create_review(new_review("acme/portal", 7, "aaa1111", 1))
        .unwrap()
        .id;
    link(&store, id, Some("s-1"), None);
    assert_eq!(on(&store, id), None);

    // The records are joined later: what has no Mac is the first one's.
    store.note_mac(&desktop()).unwrap();
    store.note_mac(&laptop()).unwrap();
    assert_eq!(on(&store, id).as_deref(), Some("Desktop"));

    link(&store, id, Some("s-1"), Some(LAPTOP));
    assert_eq!(on(&store, id).as_deref(), Some("Laptop"));
    // Another link alone moves nothing, whoever makes it.
    link(&store, id, None, Some(DESKTOP));
    assert_eq!(on(&store, id).as_deref(), Some("Laptop"));
    // A name is always the newest, and a new session without a Mac takes no old one.
    store.note_mac(&caller(LAPTOP, "Kitchen", false)).unwrap();
    assert_eq!(on(&store, id).as_deref(), Some("Kitchen"));
    link(&store, id, Some("s-2"), None);
    assert_eq!(on(&store, id).as_deref(), Some("Desktop"));
}

#[test]
fn a_message_from_a_mac_that_may_not_sign_off_is_no_approval() {
    let (_dir, store) = temp_store();
    let id = store
        .create_review(new_review("acme/portal", 7, "aaa1111", 1))
        .unwrap()
        .id;
    for who in [desktop(), laptop()] {
        store.note_mac(&who).unwrap();
    }
    let say = |who: &Caller| {
        store
            .ask_session_from(id, ReviewLayerName::Draft, None, "Yes, post it.", who)
            .unwrap()
    };
    say(&Caller::default());
    say(&desktop());
    say(&caller(LAPTOP, "Laptop", true));
    let last = say(&laptop());
    assert_eq!(
        (last.approval, last.mac_name.as_deref()),
        (Some(false), Some("Laptop"))
    );

    // **As it was at that moment**: the right that the Mac gets later changes nothing.
    store.note_mac(&caller(LAPTOP, "Laptop", true)).unwrap();
    let read: Vec<Value> = store
        .messages(id)
        .unwrap()
        .iter()
        .map(|message| serde_json::to_value(message).unwrap())
        .collect();
    for message in &read[..3] {
        assert!(message.get("approval").is_none() && message.get("mac_name").is_none());
    }
    assert_eq!(read[3]["approval"], false);
    assert_eq!(read[3]["mac_name"], "Laptop");
}

/// A run whose folder has all its files, and the review it is of.
fn a_run(store: &Store) -> (i64, TempDir, NewEvidenceRun, Vec<String>) {
    let id = store
        .create_review(new_review("example/larder", 42, HEAD_1, 1))
        .unwrap()
        .id;
    let folder = TempDir::new().unwrap();
    let document: Value = serde_json::from_str(RUN_1).unwrap();
    let files = review_desk_store::evidence::named_files(&document);
    assert!(!files.is_empty());
    for file in &files {
        let path = folder.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, file).unwrap();
    }
    let run = NewEvidenceRun {
        document: RUN_1.to_string(),
        artifact_url: None,
        dir: folder.path().to_path_buf(),
    };
    (id, folder, run, files)
}

/// The folders of copies beside the store.
fn copies(store: &Store) -> usize {
    fs::read_dir(store.path().parent().unwrap().join("evidence-files")).map_or(0, Iterator::count)
}

#[test]
fn files_from_another_mac_are_kept_after_their_folder_is_gone() {
    let (dir, store) = temp_store();
    let (id, folder, run, files) = a_run(&store);
    fs::write(folder.path().join("not-named.txt"), "x").unwrap();
    let recorded = store.put_evidence_run_from(id, &run, &laptop()).unwrap();
    assert!(!Path::new(&recorded.dir).join("not-named.txt").exists());
    drop(folder);
    // They have a list, so `evidence gather` knows them.
    let told = store.gather_evidence().unwrap().remove(0);
    assert_eq!(told.outcome, GatherOutcome::AlreadyCopied);
    let whole = |file: &EvidenceFile| file.state == EvidenceFileState::Kept;
    assert!(!told.files.is_empty() && told.files.iter().all(whole));
    for file in &files {
        let kept = store.evidence_file(id, 1, file).unwrap();
        assert_eq!(&fs::read_to_string(kept).unwrap(), file);
    }

    // **The whole folder of the store on another Mac, at another path.**
    let moved = TempDir::new().unwrap();
    let to = moved.path().join("elsewhere");
    drop(store);
    fs::rename(dir.path(), &to).unwrap();
    let store = Store::open(to.join(db_path(&dir).file_name().unwrap())).unwrap();
    for file in &files {
        store.evidence_file(id, 1, file).unwrap();
    }

    // The same run again replaces its copy, and the review takes it along.
    let (again, _folder) = {
        let folder = TempDir::new().unwrap();
        for file in &files {
            let path = folder.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "newer").unwrap();
        }
        let again = NewEvidenceRun {
            dir: folder.path().to_path_buf(),
            ..run
        };
        (again, folder)
    };
    store.put_evidence_run_from(id, &again, &laptop()).unwrap();
    assert_eq!(copies(&store), 1);
    let kept = store.evidence_file(id, 1, &files[0]).unwrap();
    assert_eq!(fs::read_to_string(kept).unwrap(), "newer");
    store.delete_review(id).unwrap();
    assert_eq!(copies(&store), 0);
}

#[test]
fn a_run_whose_files_cannot_all_be_kept_is_not_recorded() {
    let (_dir, store) = temp_store();
    let (id, folder, run, files) = a_run(&store);
    let first = folder.path().join(&files[0]);

    fs::remove_file(&first).unwrap();
    let missing = store.put_evidence_run_from(id, &run, &laptop());
    assert!(missing.unwrap_err().to_string().contains(&files[0]));

    let outside = TempDir::new().unwrap();
    let secret = outside.path().join("secret");
    fs::write(&secret, "s").unwrap();
    std::os::unix::fs::symlink(&secret, &first).unwrap();
    assert!(store.put_evidence_run_from(id, &run, &laptop()).is_err());

    assert!(store.list_evidence_runs(id).unwrap().is_empty());
    assert_eq!(copies(&store), 0);
}

/// Here a file that is not there does not exist, so it is listed. From another Mac it may only not
/// have arrived.
#[test]
fn a_missing_file_is_listed_here_and_refused_from_another_mac() {
    for who in [Caller::default(), desktop(), laptop()] {
        let (_dir, store) = temp_store();
        let (id, folder, run, files) = a_run(&store);
        fs::remove_file(folder.path().join(&files[0])).unwrap();
        let recorded = store.put_evidence_run_from(id, &run, &who);
        if who == laptop() {
            assert_eq!(recorded.unwrap_err().code(), "invalid_value");
            assert_eq!(copies(&store), 0);
            continue;
        }
        recorded.unwrap();
        assert_eq!(copies(&store), 1);
        let list = store.evidence_files(id, 1).unwrap().unwrap().files;
        let lost: Vec<_> = list
            .iter()
            .filter(|file| file.state == EvidenceFileState::NotKept)
            .map(|file| &file.path)
            .collect();
        assert_eq!(lost, [&files[0]]);
    }
}

/// A run from another Mac that does not arrive whole takes nothing from the one that did.
#[test]
fn a_run_that_did_not_arrive_whole_leaves_the_earlier_one() {
    let (_dir, store) = temp_store();
    let (id, folder, run, files) = a_run(&store);
    store.put_evidence_run_from(id, &run, &laptop()).unwrap();
    fs::remove_file(folder.path().join(&files[0])).unwrap();
    let again = store.put_evidence_run_from(id, &run, &laptop());
    assert_eq!(again.unwrap_err().code(), "invalid_value");
    assert_eq!(copies(&store), 1);
    for file in &files {
        store.evidence_file(id, 1, file).unwrap();
    }
}

/// A question that nobody has read is told again after a while. **Not when the session may have
/// the notice already**, or it would be typed twice. A fresh session has had nothing.
#[test]
fn a_notice_that_may_have_been_typed_is_never_followed_by_another_to_that_session() {
    for (end, again) in [
        (NoticeEnd::Delivered, true),
        (NoticeEnd::Unconfirmed, false),
        (NoticeEnd::Dropped, false),
    ] {
        let clock = Clock::fixed(1_763_900_000);
        let dir = TempDir::new().unwrap();
        let store = Store::open_with_clock(db_path(&dir), clock.clone()).unwrap();
        for who in [desktop(), laptop()] {
            store.note_mac(&who).unwrap();
        }
        let id = store
            .create_review(new_review("acme/portal", 7, "aaa1111", 1))
            .unwrap()
            .id;
        link(&store, id, Some("9f2c1a7b"), Some(LAPTOP));
        store
            .ask_session(id, ReviewLayerName::Draft, "Why?")
            .unwrap();
        let question = store.messages_to_hand_over().unwrap().remove(0);
        let notice = store.notice_for(&question, LAPTOP, "One question").unwrap();
        store.end_notice(&notice, end).unwrap();

        clock.advance(HANDOVER_AGAIN_AFTER_SECS + 1);
        let offered = || store.messages_to_hand_over().unwrap().len();
        assert_eq!(offered(), usize::from(again), "{end:?}");
        link(&store, id, Some("0d4e8b21"), Some(LAPTOP));
        assert_eq!(offered(), 1, "a fresh session, after {end:?}");
    }
}

/// A desk both Macs are known on, and a review whose session was linked before that.
fn a_review_from_before(store: &Store, pr: i64) -> i64 {
    let id = store
        .create_review(new_review("acme/portal", pr, "aaa1111", 1))
        .unwrap()
        .id;
    link(store, id, Some("9f2c1a7b"), None);
    for who in [desktop(), laptop()] {
        store.note_mac(&who).unwrap();
    }
    id
}

/// What a notice came to on one Mac says nothing about a session on another.
#[test]
fn a_question_is_sent_to_the_mac_a_session_turns_out_to_be_on() {
    let (_dir, store) = temp_store();
    let id = a_review_from_before(&store, 7);
    store
        .ask_session(id, ReviewLayerName::Draft, "Why?")
        .unwrap();
    let question = store.messages_to_hand_over().unwrap().remove(0);
    let notice = store.notice_for(&question, DESKTOP, "One").unwrap();
    store.end_notice(&notice, NoticeEnd::Dropped).unwrap();
    assert!(store.messages_to_hand_over().unwrap().is_empty());

    link(&store, id, Some("9f2c1a7b"), Some(LAPTOP));
    let again = store.messages_to_hand_over().unwrap();
    assert_eq!(again[0].mac.as_ref().unwrap().name, "Laptop");
}

#[test]
fn the_same_session_on_the_same_mac_answers_no_request_for_a_fresh_one() {
    let (_dir, store) = temp_store();
    let id = a_review_from_before(&store, 7);
    let waits = || store.fresh_session_request(id).unwrap().is_some();
    store.request_fresh_session(id).unwrap();
    // It had no Mac, which means this one.
    link(&store, id, Some("9f2c1a7b"), Some(DESKTOP));
    assert!(waits());
    link(&store, id, Some("9f2c1a7b"), None);
    assert!(waits());
    link(&store, id, Some("9f2c1a7b"), Some(LAPTOP));
    assert!(!waits(), "one on another Mac is another session");
}

#[test]
fn a_notice_about_a_review_that_left_the_desk_is_not_sent() {
    let (_dir, store) = temp_store();
    let (first, second) = (
        a_review_from_before(&store, 7),
        a_review_from_before(&store, 8),
    );
    let ask = |id| {
        store
            .ask_session(id, ReviewLayerName::Draft, "Why?")
            .unwrap();
        let offered = store.messages_to_hand_over().unwrap();
        let question = offered.iter().find(|one| one.message.review_id == id);
        store.notice_for(question.unwrap(), DESKTOP, "One").unwrap()
    };
    assert_eq!(ask(first).review_id, first);
    // The Mac was away, and then the developer dismissed the first.
    store.dismiss_review(first, "Not needed").unwrap();
    assert_eq!(ask(second).review_id, second);
}

#[test]
fn a_file_named_from_the_folder_it_is_in_is_kept() {
    let (_dir, store) = temp_store();
    let (id, _folder, mut run, files) = a_run(&store);
    let dotted = format!("./{}", files[0]);
    run.document = run
        .document
        .replace(&format!("\"{}\"", files[0]), &format!("\"{dotted}\""));
    store.put_evidence_run_from(id, &run, &laptop()).unwrap();
    let kept = store.evidence_file(id, 1, &dotted).unwrap();
    assert_eq!(fs::read_to_string(kept).unwrap(), files[0]);
}

/// Millryte types a notice once per id. **A store that was put back must not use one again**, or
/// the Mac says "delivered" and types nothing.
#[test]
fn two_stores_with_the_same_past_never_make_the_same_notice_id() {
    let ids: Vec<String> = (0..2)
        .map(|_| {
            let (_dir, store) = temp_store();
            let id = a_review_from_before(&store, 7);
            store
                .ask_session(id, ReviewLayerName::Draft, "Why?")
                .unwrap();
            let question = store.messages_to_hand_over().unwrap().remove(0);
            store.notice_for(&question, DESKTOP, "One").unwrap().id
        })
        .collect();
    assert_ne!(ids[0], ids[1]);
}

/// The document may name one picture as itself and as its small version.
#[test]
fn a_read_only_file_that_is_named_twice_is_kept_once() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, store) = temp_store();
    let (id, folder, mut run, files) = a_run(&store);
    let mut document: Value = serde_json::from_str(&run.document).unwrap();
    let item = document["evidence"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["file"] == files[0])
        .unwrap();
    item["thumb"] = json!(format!("./{}", files[0]));
    run.document = document.to_string();
    let picture = folder.path().join(&files[0]);
    fs::set_permissions(&picture, fs::Permissions::from_mode(0o444)).unwrap();
    store.put_evidence_run_from(id, &run, &laptop()).unwrap();
    let kept = store.evidence_file(id, 1, &files[0]).unwrap();
    assert_eq!(fs::read_to_string(kept).unwrap(), files[0]);
    store.delete_review(id).unwrap();
    assert_eq!(copies(&store), 0);
}

/// Whatever moment a command was killed at, its copies go, and nothing that a run or another
/// store needs goes with them.
#[test]
fn copies_that_a_killed_command_left_are_removed() {
    for by_a_later_run in [false, true] {
        let (dir, store) = temp_store();
        let (id, _folder, run, files) = a_run(&store);
        store.put_evidence_run_from(id, &run, &laptop()).unwrap();
        let beside = dir.path().join("evidence-files");
        let recorded = fs::read_dir(&beside)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();

        let name = store
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let left = |folder: &Path, of: &str| {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join("half.png"), "x").unwrap();
            fs::write(folder.with_extension("unfinished"), of).unwrap();
        };
        let (ours, theirs) = (
            beside.join("review-1-run-2-aa"),
            beside.join("review-1-run-2-bb"),
        );
        left(&ours, &name);
        left(&theirs, "another.db");
        // Killed after its run was recorded, before the mark was gone.
        fs::write(recorded.with_extension("unfinished"), &name).unwrap();

        if by_a_later_run {
            store.put_evidence_run_from(id, &run, &laptop()).unwrap();
        } else {
            store.remove_unfinished_copies().unwrap();
            assert!(recorded.is_dir());
        }
        assert!(!ours.exists() && theirs.is_dir(), "{by_a_later_run}");
        assert_eq!(
            copies(&store),
            3,
            "the recorded one, and the other store's with its mark"
        );
        store.evidence_file(id, 1, &files[0]).unwrap();
    }
}
