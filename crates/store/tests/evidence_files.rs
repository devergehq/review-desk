//! The copies of the evidence runs' files beside the store, and `evidence gather`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{db_path, new_review, temp_store};
use review_desk_store::evidence::named_files;
use review_desk_store::{
    sha256_hex, EvidenceFileState, GatherOutcome, GatheredRun, NewEvidenceRun, NewFinding, Store,
};
use serde_json::{json, Value};
use tempfile::TempDir;

const RUN_1: &str = include_str!("fixtures/evidence/synthetic.run-1.evidence.json");
const RUN_2: &str = include_str!("fixtures/evidence/synthetic.evidence.json");

fn names(document: &str) -> Vec<String> {
    named_files(&serde_json::from_str(document).unwrap())
}

/// Each file a document names, holding `says` and its own name.
fn make(folder: &Path, document: &str, says: &str) {
    for file in names(document) {
        let path = folder.join(&file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("{says} {file}")).unwrap();
    }
}

fn run(document: &str, folder: &Path) -> NewEvidenceRun {
    NewEvidenceRun {
        document: document.to_string(),
        artifact_url: None,
        dir: folder.to_path_buf(),
    }
}

fn review(store: &Store, pr: i64) -> i64 {
    store
        .create_review(new_review("example/larder", pr, "9803f33", 1))
        .unwrap()
        .id
}

fn beside(store: &Store) -> PathBuf {
    store.path().parent().unwrap().join("evidence-files")
}

fn copies(store: &Store) -> usize {
    fs::read_dir(beside(store)).map_or(0, Iterator::count)
}

/// What a run's page is shown for a file.
fn shown(store: &Store, review: i64, run: i64, file: &str) -> String {
    fs::read_to_string(store.evidence_file(review, run, file).unwrap()).unwrap()
}

/// The stored `dir` of every run, read past the store.
fn dirs(store: &Store) -> Vec<String> {
    let conn = rusqlite::Connection::open(store.path()).unwrap();
    let mut all = conn
        .prepare("SELECT dir FROM evidence_runs ORDER BY review_id, run_n")
        .unwrap();
    let rows = all.query_map([], |row| row.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

/// Put a run back to what an earlier version recorded: no copy, and the folder it was made in.
fn as_before(store: &Store, review: i64, run: i64, folder: &Path) {
    let conn = rusqlite::Connection::open(store.path()).unwrap();
    let real = folder.canonicalize().unwrap();
    let copy: String = conn
        .query_row(
            "SELECT dir FROM evidence_runs WHERE review_id = ?1 AND run_n = ?2",
            [review, run],
            |row| row.get(0),
        )
        .unwrap();
    if Path::new(&copy).is_relative() {
        fs::remove_dir_all(store.path().parent().unwrap().join(copy)).unwrap();
    }
    conn.execute(
        "UPDATE evidence_runs SET dir = ?3 WHERE review_id = ?1 AND run_n = ?2",
        rusqlite::params![review, run, real.to_str().unwrap()],
    )
    .unwrap();
}

fn written_at(path: &Path, seconds: i64) {
    let time = UNIX_EPOCH + Duration::from_secs(seconds as u64);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

/// Everything in a folder: path, text and time of writing.
fn picture_of(folder: &Path) -> Vec<(PathBuf, String, SystemTime)> {
    let mut all = Vec::new();
    let mut open = vec![folder.to_path_buf()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(next).unwrap().flatten() {
            if entry.path().is_dir() {
                open.push(entry.path());
            } else {
                let time = entry.metadata().unwrap().modified().unwrap();
                all.push((
                    entry.path(),
                    fs::read_to_string(entry.path()).unwrap(),
                    time,
                ));
            }
        }
    }
    all.sort();
    all
}

fn of(run: &GatheredRun, state: EvidenceFileState) -> Vec<&str> {
    let files = run.files.iter().filter(|file| file.state == state);
    files.map(|file| file.path.as_str()).collect()
}

#[test]
fn two_runs_from_the_same_folder_each_keep_their_own_files() {
    let (_dir, store) = temp_store();
    let id = review(&store, 42);
    let folder = TempDir::new().unwrap();
    make(folder.path(), RUN_1, "first");
    store
        .put_evidence_run(id, &run(RUN_1, folder.path()))
        .unwrap();
    store.open_review("example/larder", 42, "9cf7e93").unwrap();
    make(folder.path(), RUN_2, "second");
    store
        .put_evidence_run(id, &run(RUN_2, folder.path()))
        .unwrap();
    drop(folder);

    let both: Vec<String> = names(RUN_1)
        .into_iter()
        .filter(|file| names(RUN_2).contains(file))
        .collect();
    assert!(!both.is_empty(), "the two examples name one file in common");
    for file in &both {
        assert_eq!(shown(&store, id, 1, file), format!("first {file}"));
        assert_eq!(shown(&store, id, 2, file), format!("second {file}"));
    }
}

#[test]
fn a_recorded_run_has_a_list_with_the_checksum_of_each_file() {
    let (_dir, store) = temp_store();
    let id = review(&store, 42);
    let folder = TempDir::new().unwrap();
    make(folder.path(), RUN_1, "first");
    let gone = names(RUN_1)[0].clone();
    fs::remove_file(folder.path().join(&gone)).unwrap();
    fs::write(folder.path().join("not-named.txt"), "x").unwrap();
    let recorded = store
        .put_evidence_run(id, &run(RUN_1, folder.path()))
        .unwrap();
    assert!(!Path::new(&recorded.dir).join("not-named.txt").exists());

    let list = store.evidence_files(id, 1).unwrap().unwrap();
    assert_eq!((list.review_id, list.run_n), (id, 1));
    assert_eq!(Path::new(&list.from), folder.path().canonicalize().unwrap());
    for file in &list.files {
        if file.path == gone {
            assert_eq!(file.state, EvidenceFileState::NotKept);
            assert_eq!(file.why.as_deref(), Some("it is not there"));
            continue;
        }
        let text = format!("first {}", file.path);
        assert_eq!(file.state, EvidenceFileState::Kept);
        assert_eq!(file.sha256.as_ref().unwrap(), &sha256_hex(text.as_bytes()));
        assert_eq!(file.bytes, Some(text.len() as u64));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&recorded.dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "only this user can open it");
    }
}

#[test]
fn the_copies_go_with_their_run_and_move_with_the_store() {
    let (dir, store) = temp_store();
    let id = review(&store, 42);
    let folder = TempDir::new().unwrap();
    make(folder.path(), RUN_1, "first");
    store
        .put_evidence_run(id, &run(RUN_1, folder.path()))
        .unwrap();
    make(folder.path(), RUN_1, "again");
    store
        .put_evidence_run(id, &run(RUN_1, folder.path()))
        .unwrap();
    assert_eq!(copies(&store), 1, "the same run again replaces its copy");
    let file = names(RUN_1)[0].clone();
    assert_eq!(shown(&store, id, 1, &file), format!("again {file}"));

    let elsewhere = TempDir::new().unwrap();
    let to = elsewhere.path().join("moved");
    drop(store);
    fs::rename(dir.path(), &to).unwrap();
    let store = Store::open(to.join(db_path(&dir).file_name().unwrap())).unwrap();
    assert_eq!(shown(&store, id, 1, &file), format!("again {file}"));

    store.delete_review(id).unwrap();
    assert_eq!(copies(&store), 0);
}

#[test]
fn a_refused_run_copies_nothing() {
    let (_dir, store) = temp_store();
    let id = review(&store, 42);
    let folder = TempDir::new().unwrap();
    make(folder.path(), RUN_2, "second");
    assert!(store
        .put_evidence_run(id, &run(RUN_2, folder.path()))
        .is_err());
    assert_eq!(copies(&store), 0);
}

/// A run from before: one file is gone, one was written over later, one is a link out.
#[test]
fn gather_copies_what_is_there_and_names_the_rest() {
    let (_dir, store) = temp_store();
    let id = review(&store, 42);
    let folder = TempDir::new().unwrap();
    make(folder.path(), RUN_1, "first");
    let put_at = store
        .put_evidence_run(id, &run(RUN_1, folder.path()))
        .unwrap()
        .put_at;
    as_before(&store, id, 1, folder.path());

    let all = names(RUN_1);
    let (gone, later, link) = (&all[0], &all[1], &all[2]);
    for file in &all {
        written_at(&folder.path().join(file), put_at);
    }
    written_at(&folder.path().join(later), put_at + 1);
    fs::remove_file(folder.path().join(gone)).unwrap();
    let outside = TempDir::new().unwrap();
    fs::write(outside.path().join("private"), "private").unwrap();
    fs::remove_file(folder.path().join(link)).unwrap();
    std::os::unix::fs::symlink(outside.path().join("private"), folder.path().join(link)).unwrap();
    let before = picture_of(folder.path());

    let first = store.gather_evidence().unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].outcome, GatherOutcome::Copied);
    assert_eq!(of(&first[0], EvidenceFileState::MayHaveChanged), [later]);
    assert_eq!(of(&first[0], EvidenceFileState::NotKept), [gone, link]);
    assert_eq!(
        of(&first[0], EvidenceFileState::Kept).len(),
        first[0].files.len() - 3
    );
    assert_eq!(
        picture_of(folder.path()),
        before,
        "the old folder is as it was"
    );
    let recorded = (dirs(&store), copies(&store));

    // Again, and with the old folder gone: the same answer, marks and all, and no new copy.
    drop(folder);
    let again = store.gather_evidence().unwrap();
    assert_eq!(again[0].outcome, GatherOutcome::AlreadyCopied);
    assert_eq!(
        (&again[0].files, &again[0].from),
        (&first[0].files, &first[0].from)
    );
    assert_eq!((dirs(&store), copies(&store)), recorded);
    assert_eq!(shown(&store, id, 1, later), format!("first {later}"));
    assert!(store.evidence_file(id, 1, link).is_err());
}

#[test]
fn gather_changes_no_row_but_the_dir_and_leaves_a_run_with_nothing_there() {
    let (_dir, store) = temp_store();
    let (kept, lost, none) = (review(&store, 1), review(&store, 2), review(&store, 3));
    let mut without: Value = serde_json::from_str(RUN_1).unwrap();
    let items = without["evidence"].as_array_mut().unwrap();
    items.retain(|item| item.get("file").is_none());
    let without = without.to_string();
    let folders = [(); 3].map(|()| TempDir::new().unwrap());
    for (id, document, folder) in [
        (kept, RUN_1, &folders[0]),
        (lost, RUN_1, &folders[1]),
        (none, without.as_str(), &folders[2]),
    ] {
        make(folder.path(), document, "first");
        store
            .put_evidence_run(id, &run(document, folder.path()))
            .unwrap();
        as_before(&store, id, 1, folder.path());
    }
    let rows = || {
        [kept, lost, none].map(|id| {
            let mut row = store.get_evidence_run(id, Some(1)).unwrap();
            row.dir = String::new();
            (row, store.evidence_document(id, 1).unwrap())
        })
    };
    let (before, old) = (rows(), dirs(&store));
    let [_first, second, _third] = folders;
    drop(second);

    let told = store.gather_evidence().unwrap();
    let outcomes: Vec<GatherOutcome> = told.iter().map(|run| run.outcome).collect();
    assert_eq!(
        outcomes,
        [
            GatherOutcome::Copied,
            GatherOutcome::NoneThere,
            GatherOutcome::NamesNoFile
        ]
    );
    assert_eq!(
        of(&told[1], EvidenceFileState::NotKept).len(),
        told[1].files.len()
    );
    assert!(told[2].files.is_empty());
    assert_eq!(rows(), before);
    assert_eq!(dirs(&store)[1..], old[1..]);
    assert_eq!(copies(&store), 1);
}

/// A run that fails is as it was, the runs after it are copied, and the next call finishes it.
#[test]
fn a_run_that_fails_is_named_and_does_not_stop_the_others() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, store) = temp_store();
    let ids = [review(&store, 1), review(&store, 2)];
    let folders = [(); 2].map(|()| TempDir::new().unwrap());
    for (id, folder) in ids.into_iter().zip(&folders) {
        make(folder.path(), RUN_1, "first");
        store
            .put_evidence_run(id, &run(RUN_1, folder.path()))
            .unwrap();
        as_before(&store, id, 1, folder.path());
    }
    let old = dirs(&store);
    // One that cannot be read, and then its folder, where nobody can even see whether it is there.
    let picture = folders[0].path().join(names(RUN_1).pop().unwrap());
    for closed in [picture.as_path(), picture.parent().unwrap()] {
        let open = fs::metadata(closed).unwrap().permissions();
        fs::set_permissions(closed, fs::Permissions::from_mode(0o000)).unwrap();
        let told = store.gather_evidence();
        fs::set_permissions(closed, open).unwrap();

        let told = told.unwrap();
        assert_eq!(told[0].outcome, GatherOutcome::Failed);
        assert_eq!((told[0].review_id, told[0].run_n), (ids[0], 1));
        assert!(told[0].why.as_ref().unwrap().contains("cannot keep a copy"));
        assert_ne!(told[1].outcome, GatherOutcome::Failed);
        assert_eq!(dirs(&store)[0], old[0]);
        assert_ne!(dirs(&store)[1], old[1], "the run after it is copied");
        assert_eq!(copies(&store), 1, "nothing half made is left");
    }

    let list = beside(&store)
        .join("..")
        .join(&dirs(&store)[1])
        .join("review-desk-files.json");
    let text = fs::read_to_string(&list).unwrap();
    fs::write(&list, "{").unwrap();
    let told = store.gather_evidence().unwrap();
    assert_eq!(told[0].outcome, GatherOutcome::Copied);
    assert_eq!(told[1].outcome, GatherOutcome::Failed);
    fs::write(&list, text).unwrap();
    for run in store.gather_evidence().unwrap() {
        assert_eq!(run.outcome, GatherOutcome::AlreadyCopied);
        assert_eq!(run.why, None);
    }
}

/// The copy may be the only one left, so a run whose files are gone meanwhile replaces nothing.
#[test]
fn the_same_run_again_never_loses_a_file_that_only_its_copy_has() {
    for all_gone in [false, true] {
        let (_dir, store) = temp_store();
        let id = review(&store, 42);
        let folder = TempDir::new().unwrap();
        make(folder.path(), RUN_1, "first");
        store
            .put_evidence_run(id, &run(RUN_1, folder.path()))
            .unwrap();
        let state = || {
            let row = store.get_evidence_run(id, Some(1)).unwrap();
            (row, picture_of(&beside(&store)))
        };
        let before = state();
        let gone = if all_gone {
            names(RUN_1)
        } else {
            vec![names(RUN_1).pop().unwrap()]
        };
        for file in &gone {
            // The document may name one file twice.
            let _ = fs::remove_file(folder.path().join(file));
        }

        let mut again = run(RUN_1, folder.path());
        again.artifact_url = Some("https://example.com/page".to_string());
        let refused = store.put_evidence_run(id, &again).unwrap_err();
        assert_eq!(refused.code(), "evidence_only_in_copy");
        assert!(refused.is_refusal());
        for file in &gone {
            assert!(refused.to_string().contains(file), "{refused}");
        }
        assert_eq!(state(), before, "all gone: {all_gone}");

        // With the files back, it is replaced, page and all.
        make(folder.path(), RUN_1, "back");
        store.put_evidence_run(id, &again).unwrap();
        let (row, _) = state();
        assert_eq!(row.artifact_url, again.artifact_url);
        assert_eq!(copies(&store), 1);
    }
}

/// The old copy goes after the new row is there for good: a commit that fails leaves both.
#[test]
fn a_run_that_cannot_be_replaced_keeps_its_copy() {
    let (_dir, store) = temp_store();
    let id = review(&store, 42);
    let folder = TempDir::new().unwrap();
    make(folder.path(), RUN_1, "first");
    store
        .put_evidence_run(id, &run(RUN_1, folder.path()))
        .unwrap();
    let old = dirs(&store);
    // Broken in the row, and found out only when the write is committed.
    let conn = rusqlite::Connection::open(store.path()).unwrap();
    conn.execute_batch(
        "CREATE TABLE probe (of INTEGER REFERENCES reviews(id) DEFERRABLE INITIALLY DEFERRED);
         CREATE TRIGGER probe_fails AFTER INSERT ON evidence_runs
         BEGIN INSERT INTO probe VALUES (-1); END;",
    )
    .unwrap();

    make(folder.path(), RUN_1, "again");
    let failed = store.put_evidence_run(id, &run(RUN_1, folder.path()));
    assert_eq!(failed.unwrap_err().code(), "database_error");
    store.remove_unfinished_copies().unwrap();
    assert_eq!(dirs(&store), old);
    assert_eq!(copies(&store), 1);
    let file = names(RUN_1)[0].clone();
    assert_eq!(shown(&store, id, 1, &file), format!("first {file}"));
}

/// Another process that is copying holds the write lock. Its copies are left alone, at once.
#[test]
fn copies_that_another_process_is_making_are_left_alone() {
    let (_dir, store) = temp_store();
    let half = beside(&store).join("review-1-run-1-aa");
    fs::create_dir_all(&half).unwrap();
    let name = store.path().file_name().unwrap().to_str().unwrap();
    fs::write(half.with_extension("unfinished"), name).unwrap();
    let other = rusqlite::Connection::open(store.path()).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();

    let began = std::time::Instant::now();
    store.remove_unfinished_copies().unwrap();
    assert!(half.is_dir());
    assert!(began.elapsed() < Duration::from_secs(2), "it did not wait");

    other.execute_batch("ROLLBACK").unwrap();
    store.remove_unfinished_copies().unwrap();
    assert_eq!(copies(&store), 0);
}

/// Whatever moment a command was killed at, its copies go, and nothing that a run or another
/// store needs goes with them.
#[test]
fn copies_that_a_killed_command_left_are_removed() {
    for by_a_gather in [false, true] {
        let (_dir, store) = temp_store();
        let id = review(&store, 42);
        let folder = TempDir::new().unwrap();
        make(folder.path(), RUN_1, "first");
        let recorded = store
            .put_evidence_run(id, &run(RUN_1, folder.path()))
            .unwrap();
        let recorded = PathBuf::from(recorded.dir);
        let name = store.path().file_name().unwrap().to_str().unwrap();
        let left = |folder: &str, of: &str| {
            let folder = beside(&store).join(folder);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("half.png"), "x").unwrap();
            fs::write(folder.with_extension("unfinished"), of).unwrap();
            folder
        };
        let ours = left("review-1-run-2-aa", name);
        let theirs = left("review-1-run-2-bb", "another.db");
        let unmarked = left("review-1-run-2-cc", name);
        fs::remove_file(unmarked.with_extension("unfinished")).unwrap();
        // Killed after its run was recorded, before the mark was gone.
        fs::write(recorded.with_extension("unfinished"), name).unwrap();

        if by_a_gather {
            store.gather_evidence().unwrap();
        } else {
            store.remove_unfinished_copies().unwrap();
        }
        assert!(recorded.is_dir() && theirs.is_dir() && unmarked.is_dir());
        assert!(!ours.exists(), "{by_a_gather}");
        assert_eq!(
            copies(&store),
            4,
            "the run's, the other store's and its mark, and one without a mark"
        );
        store.evidence_file(id, 1, &names(RUN_1)[0]).unwrap();
    }
}

/// The document may name one picture as itself and as its small version.
#[test]
fn a_read_only_file_that_is_named_twice_is_kept_once() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, store) = temp_store();
    let id = review(&store, 42);
    let folder = TempDir::new().unwrap();
    make(folder.path(), RUN_1, "first");
    let file = names(RUN_1)[0].clone();
    let dotted = format!("./{file}");
    let mut document: Value = serde_json::from_str(RUN_1).unwrap();
    let items = document["evidence"].as_array_mut().unwrap();
    let item = items.iter_mut().find(|item| item["file"] == json!(file));
    item.unwrap()["thumb"] = json!(dotted);
    let picture = folder.path().join(&file);
    fs::set_permissions(&picture, fs::Permissions::from_mode(0o444)).unwrap();
    store
        .put_evidence_run(id, &run(&document.to_string(), folder.path()))
        .unwrap();
    for name in [&file, &dotted] {
        assert_eq!(shown(&store, id, 1, name), format!("first {file}"));
    }
    store.delete_review(id).unwrap();
    assert_eq!(copies(&store), 0);
}

/// A screenshot of the first example: its id, and the file it names.
fn screenshot() -> (String, String) {
    let document: Value = serde_json::from_str(RUN_1).unwrap();
    let items = document["evidence"].as_array().unwrap();
    let item = items.iter().find(|item| item["kind"] == "screenshot");
    let text = |field: &str| item.unwrap()[field].as_str().unwrap().to_string();
    (text("id"), text("file"))
}

/// One recorded run, as an earlier version left it, whose screenshot was written over later.
fn one_written_over(store: &Store, folder: &Path) -> (i64, String) {
    let id = review(store, 42);
    make(folder, RUN_1, "first");
    let put_at = store
        .put_evidence_run(id, &run(RUN_1, folder))
        .unwrap()
        .put_at;
    as_before(store, id, 1, folder);
    for file in names(RUN_1) {
        written_at(&folder.join(file), put_at);
    }
    let (_, later) = screenshot();
    written_at(&folder.join(&later), put_at + 1);
    (id, later)
}

fn cite_the_screenshot(store: &Store, id: i64) {
    store
        .add_finding(
            id,
            NewFinding {
                claim: "It loses the row.".to_string(),
                evidence_ids: vec![screenshot().0],
                ..Default::default()
            },
        )
        .unwrap();
}

/// The files that may have changed, and those that could not be checked.
fn told(store: &Store, id: i64) -> (Vec<String>, Vec<String>) {
    let told = store.evidence_files_changed(id, 1).unwrap();
    (told.changed, told.unknown)
}

/// Told before a run is gathered and after, and to whoever signs the screenshot off.
#[test]
fn a_file_that_was_written_over_later_is_told() {
    let (_dir, store) = temp_store();
    let folder = TempDir::new().unwrap();
    let (id, later) = one_written_over(&store, folder.path());
    cite_the_screenshot(&store, id);
    for gathered in [false, true] {
        if gathered {
            store.gather_evidence().unwrap();
        }
        assert_eq!(
            told(&store, id),
            (vec![later.clone()], vec![]),
            "{gathered}"
        );
        let shots = store.posted_shots(id).unwrap();
        assert_eq!(shots.len(), 1);
        assert!(shots[0].may_have_changed == Some(true) && shots[0].attached());
    }

    // Nothing is known without the list, which must not look as if nothing had changed.
    let list = beside(&store).join("..").join(&dirs(&store)[0]);
    fs::write(list.join("review-desk-files.json"), "{").unwrap();
    let mut all = names(RUN_1);
    all.sort();
    all.dedup();
    assert_eq!(told(&store, id), (vec![], all.clone()));
    assert_eq!(store.posted_shots(id).unwrap()[0].may_have_changed, None);

    // Recorded again like that, every file keeps the doubt.
    store
        .put_evidence_run(id, &run(RUN_1, folder.path()))
        .unwrap();
    assert_eq!(told(&store, id), (all, vec![]));
}

/// Recording a run again does not make the same file any surer. Another file is a new one only
/// with another document: the same document with other pictures is the same run.
#[test]
fn a_mark_stays_until_the_file_is_another_one() {
    for gathered in [false, true] {
        let (_dir, store) = temp_store();
        let folder = TempDir::new().unwrap();
        let (id, later) = one_written_over(&store, folder.path());
        let other = names(RUN_1).into_iter().find(|file| *file != later);
        let other = other.unwrap();
        if gathered {
            store.gather_evidence().unwrap();
        }
        store
            .put_evidence_run(id, &run(RUN_1, folder.path()))
            .unwrap();
        assert_eq!(
            told(&store, id),
            (vec![later.clone()], vec![]),
            "{gathered}"
        );

        fs::write(folder.path().join(&other), "by a later run").unwrap();
        store
            .put_evidence_run(id, &run(RUN_1, folder.path()))
            .unwrap();
        let mut both = vec![later.clone(), other.clone()];
        both.sort();
        assert_eq!(told(&store, id), (both, vec![]), "{gathered}");

        make(folder.path(), RUN_1, "again");
        let mut another: Value = serde_json::from_str(RUN_1).unwrap();
        another["purpose"] = json!("Another look at the same change.");
        store
            .put_evidence_run(id, &run(&another.to_string(), folder.path()))
            .unwrap();
        assert_eq!(told(&store, id), (vec![], vec![]), "{gathered}");
    }
}

/// The way that the refusal names: the page's address is added, and nothing else changes.
#[test]
fn a_page_is_added_from_the_runs_own_copy() {
    let (_dir, store) = temp_store();
    let folder = TempDir::new().unwrap();
    let (id, later) = one_written_over(&store, folder.path());
    store.gather_evidence().unwrap();
    for file in names(RUN_1) {
        let _ = fs::remove_file(folder.path().join(file));
    }
    let copy = store.get_evidence_run(id, Some(1)).unwrap().dir;
    let refused = store.put_evidence_run(id, &run(RUN_1, folder.path()));
    let refused = refused.unwrap_err().to_string();
    assert!(refused.ends_with(&format!("--dir {copy}")), "{refused}");

    let mut again = run(RUN_1, Path::new(&copy));
    again.artifact_url = Some("https://example.com/page".to_string());
    let recorded = store.put_evidence_run(id, &again).unwrap();
    assert_eq!(recorded.artifact_url, again.artifact_url);
    assert_ne!(recorded.dir, copy);
    assert_eq!(copies(&store), 1);
    for file in names(RUN_1) {
        assert_eq!(shown(&store, id, 1, &file), format!("first {file}"));
    }
    assert_eq!(told(&store, id), (vec![later], vec![]));
}

/// Each file is answered for by itself, and one that is not in the folder is not looked at.
#[test]
fn a_file_that_cannot_be_checked_leaves_the_others_their_answer() {
    use std::os::unix::fs::symlink;
    let (_dir, store) = temp_store();
    let folder = TempDir::new().unwrap();
    let (id, later) = one_written_over(&store, folder.path());
    let mut others = names(RUN_1);
    others.retain(|file| *file != later);
    others.dedup();
    let [round, link, named] = [0, 1, 2].map(|n| others[n].clone());

    // One points at itself, so nobody can look at it. One leads to a newer file outside.
    fs::remove_file(folder.path().join(&round)).unwrap();
    symlink(folder.path().join(&round), folder.path().join(&round)).unwrap();
    let outside = TempDir::new().unwrap();
    let private = outside.path().join("private");
    fs::write(&private, "private").unwrap();
    written_at(&private, i64::from(u32::MAX));
    fs::remove_file(folder.path().join(&link)).unwrap();
    symlink(&private, folder.path().join(&link)).unwrap();
    // And one is named by its own path outside the folder.
    let document = RUN_1.replace(&named, &private.display().to_string());
    rusqlite::Connection::open(store.path())
        .unwrap()
        .execute("UPDATE evidence_runs SET document = ?1", [&document])
        .unwrap();

    assert_eq!(told(&store, id), (vec![later], vec![round]));
}

/// Only a file in the run's folder is posted, and only such a one is read when the run is
/// recorded again. A pipe that nobody writes to would hold a reader for ever.
#[test]
fn a_file_outside_the_folder_is_neither_posted_nor_read() {
    let (_dir, store) = temp_store();
    let folder = TempDir::new().unwrap();
    let (id, shot) = one_written_over(&store, folder.path());
    cite_the_screenshot(&store, id);
    let posted = store.posted_shots(id).unwrap();
    assert!(posted[0].attached() && !posted[0].leads_out);
    assert_eq!(
        posted[0].read().unwrap(),
        format!("first {shot}").as_bytes()
    );

    let outside = TempDir::new().unwrap();
    let private = outside.path().join("private");
    fs::write(&private, "private").unwrap();
    fs::remove_file(folder.path().join(&shot)).unwrap();
    std::os::unix::fs::symlink(&private, folder.path().join(&shot)).unwrap();
    let posted = store.posted_shots(id).unwrap();
    assert!(!posted[0].attached() && posted[0].leads_out);
    assert!(posted[0].read().is_err());

    fs::remove_file(&private).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&private).status();
    assert!(made.unwrap().success());
    let (path, again) = (store.path().to_path_buf(), run(RUN_1, folder.path()));
    let (done, waits) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let put = Store::open(&path).unwrap().put_evidence_run(id, &again);
        done.send(put.is_ok()).unwrap();
    });
    let put = waits.recv_timeout(Duration::from_secs(30));
    assert_eq!(put, Ok(true), "it never came back from the pipe");
    assert!(!store.posted_shots(id).unwrap()[0].attached());
}
