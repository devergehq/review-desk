//! `outcome add`.

use clap::Subcommand;
use review_desk_store::{Actor, FindingRef, NewOutcome, OutcomeKind, Store};
use serde_json::json;

use crate::error::Result;
use crate::report::Report;

#[derive(Debug, Subcommand)]
pub enum OutcomeCommand {
    /// Record what became of a finding.
    Add {
        /// The review's id.
        #[arg(long, value_name = "ID")]
        review: i64,
        /// The finding's sequence number within the review.
        #[arg(long, value_name = "FID")]
        finding: i64,
        /// One of: cut, regraded, rewritten, kept, rejected, ticketed, withdrawn,
        /// raised_again, replied, thread_resolved, code_changed_after,
        /// code_change_unknown.
        ///
        /// Recording an outcome is not making a decision: it annotates a finding and
        /// cannot move it out of the draft, change its severity or recompose the body.
        /// The developer's decisions are made in the dashboard, so the first four, ticketed,
        /// withdrawn and raised_again are refused here, whoever is named.
        #[arg(long, value_name = "VALUE")]
        kind: String,
        /// Who brought it about: author or harvester. `developer` is refused, because only
        /// they record what they decided, in the dashboard.
        #[arg(long = "by", value_name = "VALUE")]
        by: String,
        /// Anything worth saying beyond the kind.
        #[arg(long, value_name = "TEXT")]
        detail: Option<String>,
        /// When it happened, in seconds since the epoch. Defaults to now.
        #[arg(long = "at", value_name = "SECONDS")]
        at: Option<i64>,
    },
}

pub fn run(command: &OutcomeCommand) -> Result<Report> {
    match command {
        OutcomeCommand::Add {
            review,
            finding,
            kind,
            by,
            detail,
            at,
        } => {
            // Both parsed before the database is opened, so an unknown kind is refused
            // with the valid values named rather than reported as a usage error.
            let kind: OutcomeKind = kind.parse()?;
            let actor: Actor = by.parse()?;

            let store = Store::open_default()?;
            let outcome = store.add_outcome_from_session(
                FindingRef {
                    review_id: *review,
                    seq: *finding,
                },
                NewOutcome {
                    kind,
                    actor,
                    detail: detail.clone(),
                    occurred_at: *at,
                },
            )?;

            let mut plain = format!(
                "outcome {} on finding {} of review {}: {} by {}",
                outcome.id, outcome.finding_seq, outcome.review_id, outcome.kind, outcome.actor
            );
            if let Some(detail) = &outcome.detail {
                plain.push_str(&format!(" — {detail}"));
            }

            Ok(Report::new(json!({ "outcome": outcome }), plain))
        }
    }
}
