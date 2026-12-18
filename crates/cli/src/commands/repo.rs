//! `repo pr-assets`: which folder of the `pr-assets` branch a repository's review
//! screenshots go in — DEV-1554.
//!
//! Each repository already has its style, and a review uses it: `pr-<n>/` in
//! `devergehq/fini`, the ticket key in `Trilogy-Care/tc-portal`. The address is composed into
//! the body the developer signs off, so it is set here rather than guessed.

use clap::Subcommand;
use review_desk_store::{PrAssetsFolder, Store};
use serde_json::json;

use crate::error::Result;
use crate::report::Report;

#[derive(Debug, Subcommand)]
pub enum RepoCommand {
    /// Set or show the folder style a repository files its review screenshots under.
    ///
    /// **`pr`** (the default) files them under `pr-assets/pr-<n>/`. **`ticket`** files them
    /// under the review's ticket key, `pr-assets/FUE-1971/`, and a review with no ticket that
    /// cites a screenshot is then refused rather than filed under `pr-<n>/`. Without
    /// `--folder` it prints the style in force.
    PrAssets {
        /// The repository, `owner/name`.
        #[arg(long, value_name = "OWNER/NAME")]
        repo: String,

        /// `pr` or `ticket`.
        #[arg(long, value_name = "STYLE")]
        folder: Option<String>,
    },
}

pub fn run(command: &RepoCommand) -> Result<Report> {
    match command {
        RepoCommand::PrAssets { repo, folder } => {
            let store = Store::open_default()?;
            let style = match folder {
                Some(value) => store.set_pr_assets_folder(repo, PrAssetsFolder::parse(value)?)?,
                None => store.pr_assets_folder(repo)?,
            };
            let place = match style {
                PrAssetsFolder::Pr => "pr-assets/pr-<n>/",
                PrAssetsFolder::Ticket => "pr-assets/<ticket>/",
            };
            Ok(Report::new(
                json!({ "repo": repo, "pr_assets_folder": style }),
                format!("{repo} files review screenshots under {place}"),
            ))
        }
    }
}
