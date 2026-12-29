//! The copies of the evidence runs' files beside the store, and `evidence gather`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{db_path, new_review, temp_store};
use review_desk_store::evidence::named_files;
use review_desk_store::{
    sha256_hex, EvidenceFileState, GatherOutcome, GatheredRun, NewEvidenceRun, Store,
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

/// Stopped at any file, a run is as it was, and the next call finishes it.
#[test]
fn a_gather_that_fails_leaves_the_run_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, store) = temp_store();
    let ids = [review(&store, 1), review(&store, 2)];
    let folder = TempDir::new().unwrap();
    make(folder.path(), RUN_1, "first");
    for id in ids {
        store
            .put_evidence_run(id, &run(RUN_1, folder.path()))
            .unwrap();
    }
    let second = TempDir::new().unwrap();
    make(second.path(), RUN_1, "first");
    as_before(&store, ids[0], 1, folder.path());
    as_before(&store, ids[1], 1, second.path());
    let old = dirs(&store);
    let last = names(RUN_1).pop().unwrap();
    // One that cannot be read, and then its folder, where nobody can even see whether it is there.
    let picture = second.path().join(&last);
    for closed in [picture.as_path(), picture.parent().unwrap()] {
        let open = fs::metadata(closed).unwrap().permissions();
        fs::set_permissions(closed, fs::Permissions::from_mode(0o000)).unwrap();
        let answer = store.gather_evidence();
        fs::set_permissions(closed, open).unwrap();

        let failed = answer.unwrap_err();
        assert_eq!(failed.code(), "evidence_not_kept");
        assert!(!failed.is_refusal());
        assert_ne!(dirs(&store)[0], old[0], "the run before it stays copied");
        assert_eq!(dirs(&store)[1], old[1]);
        assert_eq!(copies(&store), 1, "nothing half made is left");
    }

    let told = store.gather_evidence().unwrap();
    assert_eq!(told[0].outcome, GatherOutcome::AlreadyCopied);
    assert_eq!(told[1].outcome, GatherOutcome::Copied);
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
        // Killed after its run was recorded, before the mark was gone.
        fs::write(recorded.with_extension("unfinished"), name).unwrap();

        if by_a_gather {
            store.gather_evidence().unwrap();
        } else {
            store.remove_unfinished_copies().unwrap();
        }
        assert!(recorded.is_dir() && theirs.is_dir());
        assert!(!ours.exists(), "{by_a_gather}");
        assert_eq!(
            copies(&store),
            3,
            "the run's, the other store's and its mark"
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
