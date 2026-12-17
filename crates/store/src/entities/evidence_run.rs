//! Evidence runs: what a change did when it was driven, one row per run — DEV-1549.
//!
//! The document is Locus's `evidence-run/v1`, stored whole and as written;
//! [`crate::evidence`] is what reads it. `docs/evidence-runs.md` is the plan.

use std::path::{Path, PathBuf};

use rusqlite::{params, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Result, StoreError};
use crate::evidence::{check_schema, count, find_secrets, SCHEMA_ID};
use crate::model::{string_enum, Timestamp};
use crate::normalise;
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
    /// Where the run's files are on this machine.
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
    pub fn put_evidence_run(&self, review_id: i64, new: &NewEvidenceRun) -> Result<EvidenceRun> {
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
        let dir = directory(&new.dir)?;

        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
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
        tx.commit()?;
        self.get_evidence_run(review_id, Some(counted.run_n))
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
        let rows = statement.query_map(params![review_id], row_to_run)?;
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
