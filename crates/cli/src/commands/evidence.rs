//! `evidence put` and `evidence show`: what a change did when it was run — DEV-1549.
//!
//! The document is written by Locus's `evidence-run` skill, and `docs/evidence-runs.md` says
//! what each screen draws from it.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use review_desk_store::{Caller, EvidenceRun, NewEvidenceRun, Store};
use serde::Serialize;
use serde_json::json;
use serde_json::value::RawValue;

use crate::error::{CliError, Result};
use crate::input::read_text;
use crate::report::Report;

#[derive(Debug, Subcommand)]
pub enum EvidenceCommand {
    /// Record one evidence run against a review, replacing the same run if it is there.
    ///
    /// The document is `evidence-run/v1`, checked against
    /// `contract/evidence-run.v1.schema.json` and stored exactly as written. Give it the
    /// rendered `site/evidence.json`, which is redacted and has its thumbnails filled in.
    ///
    /// **Refused, with nothing recorded**, when it does not follow the contract, when it still
    /// holds a credential (the JSON path is named, never the value), when it was run on a
    /// commit that is not the round's head, and when the round already holds a later run.
    Put {
        /// The review's id.
        #[arg(long, value_name = "ID")]
        review: i64,
        /// The run's `evidence.json`, or `-` for standard input.
        #[arg(long, value_name = "PATH")]
        file: PathBuf,
        /// Where the run's page is published. Defaults to the document's own
        /// `run.artifact_url`; must start `https://`.
        #[arg(long, value_name = "URL")]
        artifact: Option<String>,
        /// The directory the document's file paths are relative to. Defaults to the one
        /// `--file` is in. The files are served from there. Only those that come from
        /// another Mac are copied, beside the store.
        #[arg(long, value_name = "DIR")]
        dir: Option<PathBuf>,
    },

    /// Print a recorded run: the newest, or the one numbered.
    ///
    /// With `--json` it carries the whole document, byte for byte as it was put.
    Show {
        /// The review's id.
        #[arg(long, value_name = "ID")]
        review: i64,
        /// Which run. Defaults to the newest recorded on this review.
        #[arg(long, value_name = "K")]
        run: Option<i64>,
    },
}

/// A run with its document in the characters it was written in. Through a `Value` the keys
/// would come back sorted and the spacing gone.
#[derive(Serialize)]
struct Shown<'a> {
    #[serde(flatten)]
    run: &'a EvidenceRun,
    document: &'a RawValue,
}

pub fn run(command: &EvidenceCommand) -> Result<Report> {
    match command {
        EvidenceCommand::Put {
            review,
            file,
            artifact,
            dir,
        } => {
            let document = read_text(file)?;
            let dir = match dir {
                Some(dir) => dir.clone(),
                None if file == Path::new("-") => {
                    return Err(CliError::bad_input(
                        "--dir is needed",
                        "a document from standard input does not say where its files are",
                    ))
                }
                None => match file.parent() {
                    Some(parent) if parent != Path::new("") => parent.to_path_buf(),
                    _ => PathBuf::from("."),
                },
            };
            let store = Store::open_default()?;
            let recorded = store.put_evidence_run_from(
                *review,
                &NewEvidenceRun {
                    document,
                    artifact_url: artifact.clone(),
                    dir,
                },
                &Caller::of_this_command(None)?,
            )?;
            Ok(Report::new(
                json!({ "evidence": recorded }),
                line(&recorded),
            ))
        }

        EvidenceCommand::Show { review, run } => {
            let store = Store::open_default()?;
            let found = store.get_evidence_run(*review, *run)?;
            let text = store.evidence_document(*review, found.run_n)?;
            let document = RawValue::from_string(text)?;
            let shown = serde_json::to_string(&Shown {
                run: &found,
                document: &document,
            })?;
            Ok(Report::raw(
                format!("{{\"evidence\":{shown}}}"),
                line(&found),
            ))
        }
    }
}

/// `evidence run 3 of review 7 at 1c94be7: ready_with_fixes`, its counts, and its page.
fn line(run: &EvidenceRun) -> String {
    let mut lines = vec![
        format!(
            "evidence run {} of review {} at {}: {}",
            run.run_n, run.review_id, run.head_sha, run.decision
        ),
        format!("  {}", run.headline),
        format!(
            "  {} of {} criteria met, {} of {} rows met, {} not run, {} drifts, \
             {} evidence items, {} open blockers",
            run.criteria_met,
            run.criteria_total,
            run.rows_met,
            run.rows_total,
            run.rows_not_run,
            run.drifts,
            run.evidence_total,
            run.open_blockers
        ),
    ];
    match &run.artifact_url {
        Some(url) => lines.push(format!("  page: {url}")),
        None => lines.push("  page: not published".to_string()),
    }
    lines.join("\n")
}
