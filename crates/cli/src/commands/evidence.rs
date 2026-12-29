//! `evidence put` and `evidence show`: what a change did when it was run — DEV-1549.
//!
//! The document is written by Locus's `evidence-run` skill, and `docs/evidence-runs.md` says
//! what each screen draws from it.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use review_desk_store::{
    Caller, EvidenceFile, EvidenceFileState, EvidenceRun, GatherOutcome, GatheredRun,
    NewEvidenceRun, Store,
};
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
    /// commit that is not the round's head, when the round already holds a later run, and when
    /// the same run was recorded with files that are gone now: its copy may be the only one.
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
        /// `--file` is in. The files it names are copied beside the store, into a folder for
        /// this run. One that is not there is listed, and the run is recorded without it. From
        /// another Mac, all of them have to arrive.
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

    /// Copy the files of every recorded run beside the store, where the record keeps them.
    ///
    /// For runs from before `evidence put` did so itself. It lists each file that is not there,
    /// and each whose time is later than the record of its run: a later run may have written
    /// over it. Nothing is changed or deleted where the files are now. Run it as often as you
    /// like: a run that has its copy is only listed, and a file that was missing then is not
    /// looked for again.
    ///
    /// A run that fails does not stop the others. It is named at the end, the command ends with
    /// 2, and the next call tries that run again.
    Gather,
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
            let files = store.evidence_files(*review, recorded.run_n)?;
            let mut said = line(&recorded);
            match &files {
                Some(list) => said.push_str(&told(&list.files)),
                None => {
                    said.push_str("\n  no file was copied: the run names none, or none is there")
                }
            }
            Ok(Report::new(
                json!({ "evidence": recorded, "files": files }),
                said,
            ))
        }

        EvidenceCommand::Gather => {
            let runs = Store::open_default()?.gather_evidence()?;
            let failed = runs.iter().any(|run| run.outcome == GatherOutcome::Failed);
            Ok(Report::new(json!({ "runs": runs }), gathered(&runs)).incomplete(failed))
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

/// How many files were copied, and every one that needs a look, one to a line.
fn told(files: &[EvidenceFile]) -> String {
    let of = |state| files.iter().filter(move |file| file.state == state);
    let mut said = format!(
        "\n  {} of {} files copied beside the store",
        files.len() - of(EvidenceFileState::NotKept).count(),
        files.len()
    );
    for file in of(EvidenceFileState::MayHaveChanged) {
        said.push_str(&format!(
            "\n  may have changed since the run was recorded: {}",
            file.path
        ));
    }
    for file in of(EvidenceFileState::NotKept) {
        let why = file.why.as_deref().unwrap_or("no reason given");
        said.push_str(&format!("\n  not copied: {} ({why})", file.path));
    }
    said
}

/// Every run, and at the end the numbers.
fn gathered(runs: &[GatheredRun]) -> String {
    let mut lines: Vec<String> = runs
        .iter()
        .map(|run| {
            let what = match run.outcome {
                GatherOutcome::Copied => "copied now",
                GatherOutcome::AlreadyCopied => "copied before",
                GatherOutcome::NoneThere => "none of its files is there",
                GatherOutcome::NamesNoFile => "names no file",
                GatherOutcome::Failed => "NOT COPIED, see the end",
            };
            let files = if run.files.is_empty() {
                String::new()
            } else {
                told(&run.files)
            };
            format!(
                "evidence run {} of review {}: {what}, from {}{files}",
                run.run_n, run.review_id, run.from
            )
        })
        .collect();
    let of = |state| {
        let files = runs.iter().flat_map(|run| &run.files);
        files.filter(|file| file.state == state).count()
    };
    lines.push(format!(
        "{} runs. Files: {} copied, {} copied that may have changed, {} not copied",
        runs.len(),
        of(EvidenceFileState::Kept),
        of(EvidenceFileState::MayHaveChanged),
        of(EvidenceFileState::NotKept)
    ));
    for run in runs {
        if let Some(why) = &run.why {
            lines.push(format!(
                "failed, run it again: evidence run {} of review {}: {why}",
                run.run_n, run.review_id
            ));
        }
    }
    lines.join("\n")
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
