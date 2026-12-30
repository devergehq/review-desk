//! Evidence runs: what a change did when it was driven, one row per run — DEV-1549.
//!
//! The document is Locus's `evidence-run/v1`, stored whole and as written;
//! [`crate::evidence`] is what reads it. `docs/evidence-runs.md` is the plan.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, ErrorCode, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::caller::Caller;
use crate::error::{Result, StoreError};
use crate::evidence::{check_schema, count, find_secrets, named_files, SCHEMA_ID};
use crate::model::{string_enum, Timestamp};
use crate::normalise;
use crate::write::Write;
use crate::Store;

string_enum! {
    /// Whether a run drove everything, or only what was open or touched by a fix.
    EvidenceScope as "scope" {
        Full => "full",
        Surgical => "surgical",
    }
}

string_enum! {
    /// What a run decided.
    EvidenceDecision as "decision" {
        Ready => "ready",
        ReadyWithFixes => "ready_with_fixes",
        RequestChanges => "request_changes",
        Blocked => "blocked",
        CannotVerify => "cannot_verify",
    }
}

string_enum! {
    /// What became of one file that a run names.
    EvidenceFileState as "state" {
        /// Copied as it was when the run was recorded.
        Kept => "kept",
        /// Copied, but the file's time is later than the record of the run, so it may show a
        /// later run. Nothing older says what it held.
        MayHaveChanged => "may_have_changed",
        /// Not copied. `why` says the reason.
        NotKept => "not_kept",
    }
}

string_enum! {
    /// What `evidence gather` did for one run.
    GatherOutcome as "outcome" {
        Copied => "copied",
        AlreadyCopied => "already_copied",
        /// It names files, and none is there. **Its row stays as it was**, because a disk may
        /// only be away: a later call can still find them.
        NoneThere => "none_there",
        NamesNoFile => "names_no_file",
        /// Something could not be looked at or copied, and `why` says what. The run is as it was,
        /// and a later call tries it again.
        Failed => "failed",
    }
}

/// One file that a run's document names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceFile {
    /// As the document spells it.
    pub path: String,
    pub state: EvidenceFileState,
    /// Of the copy, when it was made.
    pub sha256: Option<String>,
    pub bytes: Option<u64>,
    pub why: Option<String>,
}

impl EvidenceFile {
    fn not_kept(path: &str, why: &str) -> Self {
        EvidenceFile {
            path: path.to_string(),
            state: EvidenceFileState::NotKept,
            sha256: None,
            bytes: None,
            why: Some(why.to_string()),
        }
    }
}

/// The list in a folder of copies, `review-desk-files.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceFiles {
    pub schema: String,
    pub review_id: i64,
    pub run_n: i64,
    /// The folder they were copied from.
    pub from: String,
    pub copied_at: Timestamp,
    pub files: Vec<EvidenceFile>,
}

/// One run, as `evidence gather` tells it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GatheredRun {
    pub review_id: i64,
    pub run_n: i64,
    pub from: String,
    pub outcome: GatherOutcome,
    pub files: Vec<EvidenceFile>,
    /// Why it failed.
    pub why: Option<String>,
}

/// One recorded run, without its document: what a list or Overview needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRun {
    pub review_id: i64,
    /// The document's last run. Unique with `review_id`.
    pub run_n: i64,
    /// The commit it was run at, as the document spells it.
    pub head_sha: String,
    pub scope: EvidenceScope,
    pub decision: EvidenceDecision,
    pub headline: String,
    /// The ticket's acceptance criteria, and how many are met.
    pub criteria_total: i64,
    pub criteria_met: i64,
    /// Trace notes that are not `consistent`: where the ticket or the work left the spec.
    pub drifts: i64,
    pub evidence_total: i64,
    pub rows_total: i64,
    pub rows_met: i64,
    pub rows_not_run: i64,
    /// Findings of the run's own that are blockers and still open.
    pub open_blockers: i64,
    /// The published page. Null until there is one.
    pub artifact_url: Option<String>,
    /// Where the run's files are on this machine: the copies beside the store, or the folder
    /// they were made in when there are none.
    pub dir: String,
    pub schema: String,
    pub put_at: Timestamp,
}

/// A run to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvidenceRun {
    /// `evidence.json`, as written.
    pub document: String,
    /// The published page, when the document does not already name it.
    pub artifact_url: Option<String>,
    /// The directory the document's file paths are relative to.
    pub dir: PathBuf,
}

const COLUMNS: &str = "review_id, run_n, head_sha, scope, decision, headline, criteria_total, \
                       criteria_met, drifts, evidence_total, rows_total, rows_met, rows_not_run, \
                       open_blockers, artifact_url, dir, schema, put_at";

impl Store {
    /// Record one evidence run against a review, replacing the same run if it is there.
    ///
    /// Refused, having written nothing, when the document does not follow the contract, still
    /// holds a secret, was run on a commit that is not the round's head, or is an older run
    /// than one already recorded on this round.
    ///
    /// **Its files are copied beside the store, into a folder of its own**, so that neither a
    /// later run nor the end of the session that made them takes them away. One that is not
    /// there does not refuse the run: [`Store::evidence_files`] names it. **Unless the same run
    /// has a copy of it from before**: that may be the only one left, so nothing is replaced.
    pub fn put_evidence_run(&self, review_id: i64, new: &NewEvidenceRun) -> Result<EvidenceRun> {
        self.put_evidence_run_from(review_id, new, &Caller::default())
    }

    /// The same for a call from any Mac. **A run from another Mac is recorded with all of its
    /// files or not at all.** Only what was sent is here, so a file that is not may be one that
    /// did not arrive, and that must never look like one that did not exist.
    pub fn put_evidence_run_from(
        &self,
        review_id: i64,
        new: &NewEvidenceRun,
        caller: &Caller,
    ) -> Result<EvidenceRun> {
        let document: Value = serde_json::from_str(&new.document).map_err(|error| {
            StoreError::NotTheEvidenceContract {
                at: "$".to_string(),
                rule: format!("it is not JSON: {error}"),
            }
        })?;
        // **The secret gate before anything else can quote the document.** A schema fault names
        // the value at fault, and that value could be the secret.
        if let Some(secret) = find_secrets(&document).into_iter().next() {
            return Err(StoreError::SecretInEvidence {
                at: secret.at,
                what: secret.what,
            });
        }
        check_schema(&document)?;
        let counted = count(&document)?;
        let artifact_url = page_address(
            new.artifact_url
                .as_deref()
                .or(counted.artifact_url.as_deref()),
        )?;
        let mut dir = directory(&new.dir)?;

        let tx = Write::begin(&self.conn)?;
        // Read inside the transaction: an unposted round's head moves, and a run is checked
        // against the head this row is written under.
        let review = self.get_review(review_id)?;
        if !same_commit(&counted.head_sha, &review.head_sha) {
            return Err(StoreError::EvidenceOffHead {
                review_id,
                round: review.round,
                found: counted.head_sha,
                head_sha: review.head_sha,
            });
        }
        let newest: Option<i64> = tx.query_row(
            "SELECT MAX(run_n) FROM evidence_runs WHERE review_id = ?1",
            params![review_id],
            |row| row.get(0),
        )?;
        if let Some(newest) = newest.filter(|newest| counted.run_n < *newest) {
            return Err(StoreError::OlderEvidenceRun {
                review_id,
                found: counted.run_n,
                newest,
            });
        }

        // After every check, so that a run that is refused copies nothing.
        self.remove_unfinished_locked()?;
        let before: Option<(String, String, Timestamp)> = tx
            .query_row(
                "SELECT dir, document, put_at FROM evidence_runs
                 WHERE review_id = ?1 AND run_n = ?2",
                params![review_id, counted.run_n],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        // Each file of the run as it was recorded before: what it holds now, and whether that is
        // in doubt. Recording the run again does not make the same file any surer.
        let mut held = HashMap::new();
        let mut same_document = false;
        if let Some((old, document, put_at)) = &before {
            same_document = *document == new.document;
            let folder = self.evidence_dir(old);
            let named = serde_json::from_str(document).map(|old| named_files(&old));
            let named = named.unwrap_or_default();
            let doubt = changed_files(&self.conn, old, *put_at, &named);
            for file in named {
                if let Ok(Some(there)) = plain_file(&folder, &file) {
                    if let Ok((sha256, _)) = checksum(&there) {
                        let doubted =
                            doubt.changed.contains(&file) || doubt.unknown.contains(&file);
                        held.insert(file, (sha256, doubted));
                    }
                }
            }
        }
        // Another file is a new one only when the document is another one too. The same document
        // with another picture is the same run, and the picture is from somewhere else.
        let changed = |file: &str, _, sha256: &str| match held.get(file) {
            Some((was, doubted)) if was == sha256 => *doubted,
            Some(_) => same_document,
            None => false,
        };
        // Only ever a copy of ours: a folder that a run was made in is an absolute path.
        let replaced = before.map(|(old, ..)| old).filter(|old| is_a_copy(old));
        let (kept, files) = self.keep_files(
            (review_id, counted.run_n),
            &dir,
            &named_files(&document),
            changed,
        )?;
        if caller.mac.as_ref().is_some_and(|mac| !mac.here) {
            let lost = |file: &&EvidenceFile| file.state == EvidenceFileState::NotKept;
            if let Some(file) = files.iter().find(lost) {
                return Err(StoreError::InvalidValue {
                    field: "dir",
                    value: file.path.clone(),
                    expected: format!(
                        "a file in the run's folder, which the document names ({})",
                        file.why.as_deref().unwrap_or(NOT_THERE)
                    ),
                });
            }
        }
        if let Some(old) = &replaced {
            let copy = self.evidence_dir(old);
            let lost = only_in(&copy, &files)?;
            if !lost.is_empty() {
                return Err(StoreError::EvidenceOnlyInCopy {
                    review_id,
                    run_n: counted.run_n,
                    dir: dir.into(),
                    copy: copy.display().to_string().into(),
                    files: lost.join(", ").into(),
                });
            }
        }
        if let Some(kept) = &kept {
            dir.clone_from(&kept.name);
        }
        tx.execute(
            "INSERT OR REPLACE INTO evidence_runs
                 (review_id, run_n, head_sha, scope, decision, headline, criteria_total,
                  criteria_met, drifts, evidence_total, rows_total, rows_met, rows_not_run,
                  open_blockers, artifact_url, dir, document, schema, put_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?17, ?18, ?19)",
            params![
                review_id,
                counted.run_n,
                counted.head_sha,
                counted.scope,
                counted.decision,
                counted.headline,
                counted.criteria_total,
                counted.criteria_met,
                counted.drifts,
                counted.evidence_total,
                counted.rows_total,
                counted.rows_met,
                counted.rows_not_run,
                counted.open_blockers,
                artifact_url,
                dir,
                // Bound as it arrived, never re-serialised: `evidence show` gives it back byte
                // for byte, and a hash taken of the file still matches the record.
                new.document,
                SCHEMA_ID,
                self.now(),
            ],
        )?;
        self.mark_review_active(review_id)?;
        let old = replaced.map(|old| self.mark_for_removal(&old));
        tx.commit()?;
        if let Some(kept) = kept {
            kept.stays();
        }
        // **The old copy goes last, once the new row is on the disk.** After a power cut the row
        // could otherwise name the copy that is gone. If that cannot be made sure, the old copy
        // keeps its mark, and the next clean-up asks the row.
        if old.is_some() && write_through(&self.evidence_dir(COPIES).join("..")).is_ok() {
            remove_copies(old.as_slice());
        }
        self.get_evidence_run(review_id, Some(counted.run_n))
    }

    /// Copy the files a run names out of `from` into a folder of our own, with a list of them.
    ///
    /// **A file that is not there does not stop it**: the list says so, and the others are kept.
    /// Any other failure does, and leaves nothing behind. `None` when there was no file to copy.
    /// `changed` says of a file, by its name, its time and its checksum, whether it may have
    /// changed since the run was recorded.
    fn keep_files(
        &self,
        run: (i64, i64),
        from: &str,
        named: &[String],
        changed: impl Fn(&str, Timestamp, &str) -> bool,
    ) -> Result<(Option<Kept>, Vec<EvidenceFile>)> {
        let mut names: Vec<&String> = Vec::new();
        for name in named {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        if names.is_empty() {
            return Ok((None, Vec::new()));
        }
        let not_kept = |path: &Path, source| StoreError::EvidenceNotKept {
            path: path.display().to_string(),
            source,
        };
        let root = match std::fs::canonicalize(from) {
            Ok(root) => root,
            Err(error) if is_gone(&error) => {
                let lost = |name: &&String| EvidenceFile::not_kept(name, NOT_THERE);
                return Ok((None, names.iter().map(lost).collect()));
            }
            Err(error) => return Err(not_kept(Path::new(from), error)),
        };

        let name = format!(
            "{COPIES}/review-{}-run-{}-{}",
            run.0,
            run.1,
            self.random_name()?
        );
        let folder = self.evidence_dir(&name);
        let kept = Kept {
            unfinished: folder.with_extension(UNFINISHED),
            folder,
            name,
            stays: false,
        };
        make_private(kept.folder.parent().unwrap_or(&kept.folder))?;
        std::fs::write(&kept.unfinished, self.file_name())
            .map_err(|error| not_kept(&kept.unfinished, error))?;
        make_private(&kept.folder)?;

        let mut copied: HashMap<PathBuf, PathBuf> = HashMap::new();
        let mut files = Vec::new();
        for file in names {
            if !is_inside(file) {
                files.push(EvidenceFile::not_kept(file, OUTSIDE));
                continue;
            }
            let there = match std::fs::canonicalize(root.join(file)) {
                Ok(there) => there,
                Err(error) if is_gone(&error) => {
                    files.push(EvidenceFile::not_kept(file, NOT_THERE));
                    continue;
                }
                Err(error) => return Err(not_kept(&root.join(file), error)),
            };
            if !there.starts_with(&root) || !there.is_file() {
                files.push(EvidenceFile::not_kept(file, OUTSIDE));
                continue;
            }
            let here = kept.folder.join(file);
            if let Some(folder) = here.parent() {
                make_private(folder)?;
            }
            // One picture may be named twice, as itself and as its small version. The second
            // copy could not be written over the first when that is read-only.
            let before = std::fs::canonicalize(&here).ok();
            if before
                .as_ref()
                .is_some_and(|before| copied.get(before) != Some(&there))
                || here == kept.folder.join(LIST)
            {
                files.push(EvidenceFile::not_kept(file, SAME_NAME));
                continue;
            }
            if before.is_none() {
                std::fs::copy(&there, &here).map_err(|error| not_kept(&here, error))?;
                let real = std::fs::canonicalize(&here).map_err(|error| not_kept(&here, error))?;
                copied.insert(real, there.clone());
            }
            // Asked after the copy was made, so that a write in between counts as a change.
            let written = std::fs::metadata(&there)
                .and_then(|about| about.modified())
                .map_err(|error| not_kept(&there, error))?;
            let (sha256, bytes) = checksum(&here).map_err(|error| not_kept(&here, error))?;
            files.push(EvidenceFile {
                path: file.clone(),
                state: if changed(file, seconds(written), &sha256) {
                    EvidenceFileState::MayHaveChanged
                } else {
                    EvidenceFileState::Kept
                },
                sha256: Some(sha256),
                bytes: Some(bytes),
                why: None,
            });
        }
        if copied.is_empty() {
            return Ok((None, files));
        }

        let list = EvidenceFiles {
            schema: LIST_SCHEMA.to_string(),
            review_id: run.0,
            run_n: run.1,
            from: from.to_string(),
            copied_at: self.now(),
            files,
        };
        let path = kept.folder.join(LIST);
        let text =
            serde_json::to_string_pretty(&list).map_err(|error| not_kept(&path, error.into()))?;
        std::fs::write(&path, text)
            .and_then(|()| std::fs::File::open(&path)?.sync_all())
            .map_err(|error| not_kept(&path, error))?;
        // The files are on the disk, and now their names too, up to the store's own folder.
        let store_folder = self.evidence_dir(COPIES).join("..");
        let mut folders = BTreeSet::from([kept.folder.clone(), self.evidence_dir(COPIES)]);
        folders.insert(store_folder);
        for file in list.files.iter().filter(|file| file.sha256.is_some()) {
            let here = kept.folder.join(&file.path);
            let inside = here.ancestors().skip(1);
            folders.extend(
                inside
                    .take_while(|folder| *folder != kept.folder)
                    .map(Path::to_path_buf),
            );
        }
        for folder in &folders {
            write_through(folder).map_err(|error| not_kept(folder, error))?;
        }
        Ok((Some(kept), list.files))
    }

    /// Copy the files of every run that has none beside the store yet, and say for every run
    /// what became of each file it names.
    ///
    /// **Each run changes whole or not at all**, and only its `dir`. Nothing is deleted or
    /// changed where the files come from. One that fails is told as [`GatherOutcome::Failed`],
    /// and does not keep the others from being copied. Calling it again tries that one again,
    /// with the same answer for the rest.
    pub fn gather_evidence(&self) -> Result<Vec<GatheredRun>> {
        let mut statement = self
            .conn
            .prepare("SELECT review_id, run_n FROM evidence_runs ORDER BY review_id, run_n")?;
        let runs = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<(i64, i64)>>>()?;
        let mut gathered = Vec::new();
        for run in runs {
            match self.gather_run(run) {
                Ok(told) => gathered.extend(told),
                Err(
                    error @ (StoreError::EvidenceNotKept { .. }
                    | StoreError::EvidenceListUnreadable { .. }
                    | StoreError::NotTheEvidenceContract { .. }),
                ) => {
                    let dir: Option<String> = self
                        .conn
                        .query_row(
                            "SELECT dir FROM evidence_runs WHERE review_id = ?1 AND run_n = ?2",
                            params![run.0, run.1],
                            |row| row.get(0),
                        )
                        .optional()?;
                    gathered.extend(dir.map(|dir| GatheredRun {
                        review_id: run.0,
                        run_n: run.1,
                        from: self.evidence_dir(&dir).display().to_string(),
                        outcome: GatherOutcome::Failed,
                        files: Vec::new(),
                        why: Some(error.to_string()),
                    }));
                }
                // The store itself: no other run would do better.
                Err(error) => return Err(error),
            }
        }
        Ok(gathered)
    }

    /// One run of [`Store::gather_evidence`]. `None` when it went away meanwhile.
    fn gather_run(&self, run: (i64, i64)) -> Result<Option<GatheredRun>> {
        let tx = Write::begin(&self.conn)?;
        self.remove_unfinished_locked()?;
        let row: Option<(String, String, Timestamp)> = tx
            .query_row(
                "SELECT dir, document, put_at FROM evidence_runs
                 WHERE review_id = ?1 AND run_n = ?2",
                params![run.0, run.1],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((dir, document, put_at)) = row else {
            return Ok(None);
        };
        let answer = |from: String, outcome, files| {
            Ok(Some(GatheredRun {
                review_id: run.0,
                run_n: run.1,
                from,
                outcome,
                files,
                why: None,
            }))
        };
        if is_a_copy(&dir) {
            let list = read_list(&self.evidence_dir(&dir))?;
            return answer(list.from, GatherOutcome::AlreadyCopied, list.files);
        }
        let document: Value = serde_json::from_str(&document).map_err(|error| {
            StoreError::NotTheEvidenceContract {
                at: "$".to_string(),
                rule: format!("it is not JSON: {error}"),
            }
        })?;
        let (kept, files) =
            self.keep_files(run, &dir, &named_files(&document), |_, written, _| {
                written > put_at
            })?;
        let Some(kept) = kept else {
            let outcome = if files.is_empty() {
                GatherOutcome::NamesNoFile
            } else {
                GatherOutcome::NoneThere
            };
            return answer(dir, outcome, files);
        };
        tx.execute(
            "UPDATE evidence_runs SET dir = ?3 WHERE review_id = ?1 AND run_n = ?2",
            params![run.0, run.1, kept.name],
        )?;
        tx.commit()?;
        kept.stays();
        answer(dir, GatherOutcome::Copied, files)
    }

    /// The list of a run's copied files. `None` for a run whose files are not beside the store.
    pub fn evidence_files(&self, review_id: i64, run_n: i64) -> Result<Option<EvidenceFiles>> {
        let dir: Option<String> = self
            .conn
            .query_row(
                "SELECT dir FROM evidence_runs WHERE review_id = ?1 AND run_n = ?2",
                params![review_id, run_n],
                |row| row.get(0),
            )
            .optional()?;
        dir.filter(|dir| is_a_copy(dir))
            .map(|dir| read_list(&self.evidence_dir(&dir)))
            .transpose()
    }

    /// The files of a run that may show a later run, and those of which that cannot be told.
    pub fn evidence_files_changed(&self, review_id: i64, run_n: i64) -> Result<ChangedFiles> {
        let (dir, put_at): (String, Timestamp) = self
            .conn
            .query_row(
                "SELECT dir, put_at FROM evidence_runs WHERE review_id = ?1 AND run_n = ?2",
                params![review_id, run_n],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound {
                entity: "evidence run",
                id: format!("{review_id}/{run_n}"),
            })?;
        let named = named_files(&self.evidence_value(review_id, run_n)?);
        Ok(changed_files(&self.conn, &dir, put_at, &named))
    }

    /// Remove the copies that a command left when it was killed halfway. Pictures of a client's
    /// work can be in them, and no run names them.
    ///
    /// **It never waits.** While another process is writing, a copy may be its own, still being
    /// made. That process cleans up itself, or the next start does.
    pub fn remove_unfinished_copies(&self) -> Result<()> {
        if self.unfinished_copies().is_empty() {
            return Ok(());
        }
        let waits: u32 = self
            .conn
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
        self.conn.busy_timeout(Duration::ZERO)?;
        let begun = Write::begin(&self.conn);
        self.conn
            .busy_timeout(Duration::from_millis(waits.into()))?;
        let write = match begun {
            Ok(write) => write,
            Err(error) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => {
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        self.remove_unfinished_locked()?;
        write.commit()?;
        Ok(())
    }

    /// The same **under the write lock, which a command that is copying holds**: so whatever is
    /// marked now is nobody's any more.
    fn remove_unfinished_locked(&self) -> Result<()> {
        for mark in self.unfinished_copies() {
            let folder = mark.with_extension("");
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            // Killed after the run was recorded: only the mark is left over.
            let recorded: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM evidence_runs WHERE dir = ?1)",
                params![format!("{COPIES}/{name}")],
                |row| row.get(0),
            )?;
            if !recorded && folder.exists() && std::fs::remove_dir_all(&folder).is_err() {
                // The mark stays, so that the next one tries again.
                continue;
            }
            let _ = std::fs::remove_file(&mark);
        }
        Ok(())
    }

    /// The marks of copies that are not finished. **Only this store's own**: another store in
    /// the same folder keeps its copies there too.
    fn unfinished_copies(&self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(self.evidence_dir(COPIES)) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|end| end == UNFINISHED))
            .filter(|path| std::fs::read_to_string(path).is_ok_and(|of| of == self.file_name()))
            .collect()
    }

    fn mark_for_removal(&self, copy: &str) -> PathBuf {
        let folder = self.evidence_dir(copy);
        let _ = std::fs::write(folder.with_extension(UNFINISHED), self.file_name());
        folder
    }

    /// The name of the store's own file, which stays the same when its folder is moved.
    fn file_name(&self) -> String {
        let name = self.path().file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    fn random_name(&self) -> Result<String> {
        Ok(self
            .conn
            .query_row("SELECT lower(hex(randomblob(8)))", [], |row| row.get(0))?)
    }

    pub(crate) fn evidence_dir(&self, stored: &str) -> PathBuf {
        evidence_dir(&self.conn, stored)
    }

    /// The folders of copies that a review's runs have. Read before the review goes, and
    /// removed once it has gone for good. Each is marked here, so that one is found again when
    /// this is killed in between.
    pub(crate) fn evidence_copies(&self, review_id: i64) -> Result<Vec<PathBuf>> {
        let mut statement = self
            .conn
            .prepare("SELECT dir FROM evidence_runs WHERE review_id = ?1")?;
        let dirs = statement
            .query_map(params![review_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(dirs
            .iter()
            .filter(|dir| is_a_copy(dir))
            .map(|dir| self.mark_for_removal(dir))
            .collect())
    }

    /// One run of this review: the one numbered, or the newest.
    pub fn get_evidence_run(&self, review_id: i64, run_n: Option<i64>) -> Result<EvidenceRun> {
        // Checked first, so a review that is not there is named rather than its evidence.
        self.get_review(review_id)?;
        let found = match run_n {
            Some(n) => self
                .list_evidence_runs(review_id)?
                .into_iter()
                .find(|run| run.run_n == n),
            None => self.list_evidence_runs(review_id)?.into_iter().next(),
        };
        found.ok_or_else(|| StoreError::NotFound {
            entity: "evidence run",
            id: match run_n {
                Some(n) => format!("{review_id}/{n}"),
                None => format!("{review_id} (it has none)"),
            },
        })
    }

    /// Every run recorded on this review, newest first. Not an earlier round's.
    pub fn list_evidence_runs(&self, review_id: i64) -> Result<Vec<EvidenceRun>> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {COLUMNS} FROM evidence_runs WHERE review_id = ?1 ORDER BY run_n DESC"
        ))?;
        let rows = statement.query_map(params![review_id], |row| {
            let mut run = row_to_run(row)?;
            run.dir = self.evidence_dir(&run.dir).display().to_string();
            Ok(run)
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// A run's document, exactly as it was put.
    pub fn evidence_document(&self, review_id: i64, run_n: i64) -> Result<String> {
        self.conn
            .query_row(
                "SELECT document FROM evidence_runs WHERE review_id = ?1 AND run_n = ?2",
                params![review_id, run_n],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound {
                entity: "evidence run",
                id: format!("{review_id}/{run_n}"),
            })
    }
}

/// The folder beside the store that has the copies of the runs' files.
pub const COPIES: &str = "evidence-files";

/// The ending of the mark beside a folder of copies that is being made or removed.
const UNFINISHED: &str = "unfinished";

/// Where a run's files are. **A copy of ours is stored by its path from the store's own
/// folder**, so that it is still found after the store has moved to another Mac.
pub(crate) fn evidence_dir(conn: &Connection, stored: &str) -> PathBuf {
    match conn.path().and_then(|path| Path::new(path).parent()) {
        Some(folder) if is_a_copy(stored) => folder.join(stored),
        _ => PathBuf::from(stored),
    }
}

/// Files of a run that may not be what the run made, each as its document names it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedFiles {
    /// Written after the run was recorded, so each may show a later run.
    pub changed: Vec<String>,
    /// It cannot be told, which must not read as if nothing had changed.
    pub unknown: Vec<String>,
}

/// Which of the named files may have changed since their run was recorded: what the list beside
/// the copies says, or, for a run without copies, the time of each file as it is now.
pub(crate) fn changed_files(
    conn: &Connection,
    stored: &str,
    put_at: Timestamp,
    named: &[String],
) -> ChangedFiles {
    let folder = evidence_dir(conn, stored);
    let list = is_a_copy(stored).then(|| read_list(&folder).ok());
    let mut found = ChangedFiles::default();
    for name in named.iter().collect::<BTreeSet<_>>() {
        let changed =
            match &list {
                Some(None) => None,
                Some(Some(list)) => Some(list.files.iter().any(|file| {
                    file.path == *name && file.state == EvidenceFileState::MayHaveChanged
                })),
                None => written_since(&folder, name, put_at),
            };
        match changed {
            Some(true) => found.changed.push(name.clone()),
            Some(false) => {}
            None => found.unknown.push(name.clone()),
        }
    }
    found
}

/// Whether a file was written after a moment. One that is not there, or that leads out of the
/// folder, is never shown, so there is nothing to say of it. `None` when it cannot be looked at.
fn written_since(folder: &Path, name: &str, moment: Timestamp) -> Option<bool> {
    let Some(there) = plain_file(folder, name).ok()? else {
        return Some(false);
    };
    match std::fs::metadata(there).and_then(|about| about.modified()) {
        Ok(written) => Some(seconds(written) > moment),
        Err(error) => is_gone(&error).then_some(false),
    }
}

/// Remove folders of copies. One that cannot be removed keeps its mark, so that
/// [`Store::remove_unfinished_copies`] tries again.
pub(crate) fn remove_copies(folders: &[PathBuf]) {
    for folder in folders {
        if std::fs::remove_dir_all(folder).is_ok() || !folder.exists() {
            let _ = std::fs::remove_file(folder.with_extension(UNFINISHED));
        }
    }
}

fn is_a_copy(stored: &str) -> bool {
    Path::new(stored).is_relative()
}

/// A folder of copies that is removed again unless its run was recorded.
struct Kept {
    name: String,
    folder: PathBuf,
    /// The mark beside the folder, there from before the first file until the run is recorded.
    unfinished: PathBuf,
    stays: bool,
}

impl Kept {
    fn stays(mut self) {
        self.stays = true;
        let _ = std::fs::remove_file(&self.unfinished);
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        if !self.stays {
            let _ = std::fs::remove_dir_all(&self.folder);
            let _ = std::fs::remove_file(&self.unfinished);
        }
    }
}

/// Make a folder that only this user can open: pictures of a client's work are in it.
fn make_private(folder: &Path) -> Result<()> {
    let mut make = std::fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(folder)
        .map_err(|error| StoreError::EvidenceNotKept {
            path: folder.display().to_string(),
            source: error,
        })
}

/// The list of a run's files, in its folder of copies.
const LIST: &str = "review-desk-files.json";
const LIST_SCHEMA: &str = "review-desk-evidence-files/v1";

const NOT_THERE: &str = "it is not there";
const OUTSIDE: &str = "it is not a plain file inside the run's folder";
const SAME_NAME: &str = "another file has the same name";

/// Those of the files that were not copied this time and that an earlier copy still has.
fn only_in(old: &Path, files: &[EvidenceFile]) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for file in files {
        let here = old.join(&file.path);
        if file.state != EvidenceFileState::NotKept
            || file.why.as_deref() == Some(SAME_NAME)
            || !is_inside(&file.path)
            || here == old.join(LIST)
        {
            continue;
        }
        match std::fs::symlink_metadata(&here) {
            Ok(about) if about.is_file() => found.push(file.path.clone()),
            Ok(_) => {}
            Err(error) if is_gone(&error) => {}
            Err(source) => {
                return Err(StoreError::EvidenceNotKept {
                    path: here.display().to_string(),
                    source,
                })
            }
        }
    }
    Ok(found)
}

/// Whether a name stays inside the folder it is taken from.
fn is_inside(name: &str) -> bool {
    use std::path::Component::{CurDir, Normal};
    Path::new(name)
        .components()
        .all(|part| matches!(part, Normal(_) | CurDir))
}

/// Where a named file is, links followed, when it is a plain file inside the folder. `None` when
/// it is not there or leads out, and an error when that cannot be told.
pub(crate) fn plain_file(folder: &Path, name: &str) -> std::io::Result<Option<PathBuf>> {
    let found = std::fs::canonicalize(folder)
        .and_then(|root| Ok((std::fs::canonicalize(root.join(name))?, root)));
    match found {
        Ok((there, root)) => Ok(Some(there).filter(|at| at.starts_with(root) && at.is_file())),
        Err(error) if is_gone(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Make sure that what was made, renamed or removed in a folder is on the disk. Never the
/// store's own file: closing it a second time would drop this process's locks on it.
fn write_through(folder: &Path) -> std::io::Result<()> {
    if cfg!(unix) {
        std::fs::File::open(folder)?.sync_all()?;
    }
    Ok(())
}

/// Whether an error says that there is no such file, and not that it could not be looked at.
fn is_gone(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

fn read_list(folder: &Path) -> Result<EvidenceFiles> {
    let path = folder.join(LIST);
    std::fs::read_to_string(&path)
        .and_then(|text| Ok(serde_json::from_str(&text)?))
        .map_err(|source| StoreError::EvidenceListUnreadable {
            path: path.display().to_string(),
            source,
        })
}

/// The checksum and the size of a copy, once it is on the disk.
fn checksum(path: &Path) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    file.sync_all()?;
    let mut hasher = Sha256::new();
    let mut part = vec![0; 64 * 1024];
    let mut bytes = 0;
    loop {
        let read = file.read(&mut part)?;
        if read == 0 {
            break;
        }
        hasher.update(&part[..read]);
        bytes += read as u64;
    }
    let sum = hasher.finalize();
    Ok((
        sum.iter().map(|byte| format!("{byte:02x}")).collect(),
        bytes,
    ))
}

fn seconds(time: SystemTime) -> Timestamp {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as Timestamp)
}

fn row_to_run(row: &Row<'_>) -> rusqlite::Result<EvidenceRun> {
    Ok(EvidenceRun {
        review_id: row.get("review_id")?,
        run_n: row.get("run_n")?,
        head_sha: row.get("head_sha")?,
        scope: row.get("scope")?,
        decision: row.get("decision")?,
        headline: row.get("headline")?,
        criteria_total: row.get("criteria_total")?,
        criteria_met: row.get("criteria_met")?,
        drifts: row.get("drifts")?,
        evidence_total: row.get("evidence_total")?,
        rows_total: row.get("rows_total")?,
        rows_met: row.get("rows_met")?,
        rows_not_run: row.get("rows_not_run")?,
        open_blockers: row.get("open_blockers")?,
        artifact_url: row.get("artifact_url")?,
        dir: row.get("dir")?,
        schema: row.get("schema")?,
        put_at: row.get("put_at")?,
    })
}

/// Whether two spellings name one commit. A document often abbreviates where the round holds
/// all forty characters, and either may be the short one; both are at least seven.
pub(crate) fn same_commit(a: &str, b: &str) -> bool {
    let (a, b) = (normalise::head_sha(a), normalise::head_sha(b));
    a.len().min(b.len()) >= 7 && (a.starts_with(&b) || b.starts_with(&a))
}

/// `https://` or nothing: the address is drawn as a link and never fetched, which is
/// `ticket_url`'s rule and its reason.
fn page_address(given: Option<&str>) -> Result<Option<String>> {
    let Some(url) = given.map(str::trim).filter(|url| !url.is_empty()) else {
        return Ok(None);
    };
    if !url.starts_with("https://") || url.contains(char::is_whitespace) {
        return Err(StoreError::InvalidValue {
            field: "artifact_url",
            value: url.to_string(),
            expected: "the address of the published page, starting https://".to_string(),
        });
    }
    Ok(Some(url.to_string()))
}

/// The directory in its one real spelling, so a relative path or a symlink given today still
/// names the same files when the server reads them from somewhere else.
fn directory(given: &Path) -> Result<String> {
    let refused = |why: String| StoreError::InvalidValue {
        field: "dir",
        value: given.display().to_string(),
        expected: format!("the directory holding the run's shots/ ({why})"),
    };
    let real = std::fs::canonicalize(given).map_err(|error| refused(error.to_string()))?;
    if !real.is_dir() {
        return Err(refused("it is not a directory".to_string()));
    }
    real.to_str()
        .map(str::to_string)
        .ok_or_else(|| refused("its path is not text".to_string()))
}

/* ------------------------------ what a review is shown ------------------------------ */

/// The run a review is drawn with, and whether it still describes the round's head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewEvidence {
    /// The newest run on this round, or else on the nearest earlier round that has one.
    pub run: EvidenceRun,
    /// The run's `head_sha` is not the round's head now: a push since the run.
    pub stale: bool,
    /// What `rerun.py plan` would repeat, in matrix order. Empty when not stale.
    pub stale_rows: Vec<String>,
    /// The flows a re-run would drive again, as `rerun.py plan` lists them: those whose
    /// `touches` match a changed file, and every flow of a row it repeats. Empty when not
    /// stale.
    pub stale_flows: Vec<String>,
    /// The files changed since the run's head, from the commits a session recorded with
    /// `round commits`. **`None` when they are not known**, which is not the same as none:
    /// the rows are then the open ones and those an open finding cites.
    pub stale_files: Option<Vec<String>>,
}

impl Store {
    /// The evidence a review's page is drawn with, or `None` when no round of its pull
    /// request up to this one has a run.
    pub fn review_evidence(&self, review_id: i64) -> Result<Option<ReviewEvidence>> {
        let review = self.get_review(review_id)?;
        let found: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT e.review_id, e.run_n FROM evidence_runs e
                   JOIN reviews r ON r.id = e.review_id
                  WHERE r.repo = ?1 AND r.pr = ?2 AND r.round <= ?3
                  ORDER BY r.round DESC, e.run_n DESC LIMIT 1",
                params![review.repo, review.pr, review.round],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((held_by, run_n)) = found else {
            return Ok(None);
        };
        let run = self.get_evidence_run(held_by, Some(run_n))?;
        if same_commit(&run.head_sha, &review.head_sha) {
            return Ok(Some(ReviewEvidence {
                run,
                stale: false,
                stale_rows: Vec::new(),
                stale_flows: Vec::new(),
                stale_files: Some(Vec::new()),
            }));
        }

        let stale_files = self.files_changed_since(&review, &run.head_sha)?;
        let document = self.evidence_value(held_by, run_n)?;
        let plan =
            crate::evidence::rerun_plan(&document, stale_files.as_deref().unwrap_or_default());
        Ok(Some(ReviewEvidence {
            run,
            stale: true,
            stale_rows: plan.rows,
            stale_flows: plan.flows,
            stale_files,
        }))
    }

    /// The files the commits after `since` touched, from what this round recorded.
    ///
    /// This round's `round_commits` run from the previous round's head to this one. So the
    /// answer is the commits after `since` when `since` is among them, or all of them when
    /// `since` is the previous round's head; anything else is not known.
    fn files_changed_since(
        &self,
        review: &crate::model::Review,
        since: &str,
    ) -> Result<Option<Vec<String>>> {
        let commits = self.list_round_commits(review.id)?;
        let after = match commits.iter().position(|c| same_commit(&c.sha, since)) {
            Some(at) => &commits[at + 1..],
            None => {
                let from_previous = self
                    .previous_round(review.id)?
                    .is_some_and(|previous| same_commit(&previous.head_sha, since));
                if !from_previous || commits.is_empty() {
                    return Ok(None);
                }
                &commits[..]
            }
        };
        let mut files: Vec<String> = after.iter().flat_map(|c| c.files.clone()).collect();
        files.sort();
        files.dedup();
        Ok(Some(files))
    }

    /// Where one of a run's files is on this machine, if the run names it and it is still
    /// there inside the run's directory.
    ///
    /// **Only a path the document names as an item's `file` or `thumb` is served**, so a
    /// request cannot name anything else; and the path it resolves to, links followed, must
    /// still be inside the directory, so a link planted in `shots/` cannot reach out of it.
    pub fn evidence_file(&self, review_id: i64, run_n: i64, path: &str) -> Result<PathBuf> {
        let gone = || StoreError::NotFound {
            entity: "evidence file",
            id: format!("{review_id}/{run_n}/{path}"),
        };
        let run = self.get_evidence_run(review_id, Some(run_n))?;
        let document = self.evidence_value(review_id, run_n)?;
        if !crate::evidence::named_files(&document)
            .iter()
            .any(|named| named == path)
        {
            return Err(gone());
        }
        let dir = std::fs::canonicalize(&run.dir).map_err(|_| gone())?;
        let file = std::fs::canonicalize(dir.join(path)).map_err(|_| gone())?;
        if !file.starts_with(&dir) || !file.is_file() {
            return Err(gone());
        }
        Ok(file)
    }

    /// Refuse evidence ids the review's run does not hold. With no run there is nothing to
    /// cite, so any id is refused: record the run first.
    pub(crate) fn check_evidence_ids(&self, review_id: i64, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut seen = std::collections::BTreeSet::new();
        for id in ids {
            let well_formed = id
                .strip_prefix("E-")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if !well_formed || !seen.insert(id) {
                return Err(StoreError::InvalidValue {
                    field: "evidence_ids",
                    value: id.clone(),
                    expected: "each an evidence id such as E-12, once".to_string(),
                });
            }
        }
        let held = match self.review_evidence(review_id)? {
            Some(evidence) => crate::evidence::evidence_ids(
                &self.evidence_value(evidence.run.review_id, evidence.run.run_n)?,
            ),
            None => Vec::new(),
        };
        match ids.iter().find(|id| !held.contains(id)) {
            Some(missing) => Err(StoreError::UnknownParent {
                entity: "finding",
                parent: "evidence item, in this review's evidence run,",
                id: missing.clone(),
            }),
            None => Ok(()),
        }
    }

    /// A run's document, parsed. It was JSON when it was put, so a parse failure here is a
    /// record somebody has been into by hand.
    pub fn evidence_value(&self, review_id: i64, run_n: i64) -> Result<Value> {
        serde_json::from_str(&self.evidence_document(review_id, run_n)?).map_err(|error| {
            StoreError::InvalidValue {
                field: "document",
                value: format!("evidence run {review_id}/{run_n}"),
                expected: format!("the JSON it was recorded as: {error}"),
            }
        })
    }

    /// A finding's evidence ids, in the order given.
    pub(crate) fn finding_evidence_ids(&self, review_id: i64, seq: i64) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare(
            "SELECT evidence_id FROM finding_evidence_ids
             WHERE review_id = ?1 AND finding_seq = ?2 ORDER BY position",
        )?;
        let rows = statement.query_map(params![review_id, seq], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Every finding's evidence ids on one review, by finding.
    pub(crate) fn evidence_ids_of_review(
        &self,
        review_id: i64,
    ) -> Result<std::collections::BTreeMap<i64, Vec<String>>> {
        let mut statement = self.conn.prepare(
            "SELECT finding_seq, evidence_id FROM finding_evidence_ids
             WHERE review_id = ?1 ORDER BY finding_seq, position",
        )?;
        let mut cited = std::collections::BTreeMap::<i64, Vec<String>>::new();
        for row in statement.query_map(params![review_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })? {
            let (seq, id) = row?;
            cited.entry(seq).or_default().push(id);
        }
        Ok(cited)
    }

    /// Replace the evidence a finding cites.
    ///
    /// **Refused once the draft is approved when the finding posts**: from DEV-1554 a cited
    /// screenshot goes into the posted review, so this changes what was signed off.
    pub fn set_finding_evidence_ids(
        &self,
        review_id: i64,
        seq: i64,
        ids: &[String],
    ) -> Result<crate::model::Finding> {
        let tx = Write::begin(&self.conn)?;
        let finding = self.get_finding(review_id, seq)?;
        self.check_evidence_ids(review_id, ids)?;
        if let Some(draft) = self.find_draft(review_id)? {
            if finding.is_posted() && draft.status == crate::model::DraftStatus::Approved {
                return Err(StoreError::DraftStatus {
                    review_id,
                    found: draft.status,
                    wanted: "a draft that is drafting, ready or sent back. A finding's evidence \
                             is posted with it, and an approved draft is what the session posts",
                });
            }
        }
        tx.execute(
            "DELETE FROM finding_evidence_ids WHERE review_id = ?1 AND finding_seq = ?2",
            params![review_id, seq],
        )?;
        write_evidence_ids(&tx, review_id, seq, ids)?;
        self.mark_review_active(review_id)?;
        tx.commit()?;
        self.get_finding(review_id, seq)
    }
}

/// Write a finding's evidence ids inside the caller's transaction.
pub(crate) fn write_evidence_ids(
    tx: &Connection,
    review_id: i64,
    seq: i64,
    ids: &[String],
) -> Result<()> {
    for (position, id) in (1i64..).zip(ids) {
        tx.execute(
            "INSERT INTO finding_evidence_ids (review_id, finding_seq, position, evidence_id)
             VALUES (?1, ?2, ?3, ?4)",
            params![review_id, seq, position, id],
        )?;
    }
    Ok(())
}
