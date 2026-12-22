//! Committing a review's screenshots to the repository's `pr-assets` branch — DEV-1554.
//!
//! **Called by `review-desk post` and by nothing else**, after the store has checked that the
//! draft is approved and unchanged and before GitHub is sent anything. So nothing is committed
//! for a draft that was never signed off, and the posted review never links an image that is
//! not up: a commit or a push that fails stops the post, which GitHub then never sees.
//!
//! Exactly the screenshots the posted findings carry are committed, at the addresses composed
//! into the body the developer signed off (`PostedShot::asset_path`), and never the run's
//! whole `shots/`. A file already there with the same bytes is not committed again, so a post
//! retried after a failed send commits nothing twice. Nothing is ever force-pushed: the branch
//! holds every other pull request's images too.
//!
//! **The remote is the repository on GitHub**, reached with `gh`'s login through git's
//! credential helper, so Review Desk holds no token. `REVIEW_DESK_PR_ASSETS_REMOTE` names
//! another — a path to a bare repository — which is how the tests run this without the
//! network, and is never needed otherwise.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use review_desk_harvest::HarvestError;
use review_desk_store::{PostedShot, PR_ASSETS_BRANCH};

use crate::error::{CliError, Result};

/// The variable that points the commit at another remote: for tests, a bare repository.
pub const REMOTE_ENV: &str = "REVIEW_DESK_PR_ASSETS_REMOTE";

/// What was committed: the paths under the branch, and the commit, or none when every file
/// was already there.
#[derive(Debug, Default, serde::Serialize)]
pub struct Committed {
    pub paths: Vec<String>,
    pub commit: Option<String>,
}

/// Commit `shots` to `pr-assets` on `repo`'s remote and push. Only attached shots are given.
pub fn commit(repo: &str, pr: i64, shots: &[PostedShot]) -> Result<Committed> {
    if shots.is_empty() {
        return Ok(Committed::default());
    }
    // Here as well as in `post`, so that a caller added later cannot get past it.
    if review_desk_store::safe_mode() {
        return Err(HarvestError::SafeMode.into());
    }
    let remote =
        std::env::var(REMOTE_ENV).unwrap_or_else(|_| format!("https://github.com/{repo}.git"));
    let work = Scratch::new()?;
    let dir = work.path();

    git(dir, ["init", "-q"])?;
    git(dir, ["remote", "add", "origin", remote.as_str()])?;
    // An absent branch is the first image this repository has had: start it.
    let fetched = git(
        dir,
        ["fetch", "-q", "--depth", "1", "origin", PR_ASSETS_BRANCH],
    )
    .is_ok();
    if fetched {
        git(
            dir,
            ["checkout", "-q", "-b", PR_ASSETS_BRANCH, "FETCH_HEAD"],
        )?;
    } else {
        git(dir, ["checkout", "-q", "--orphan", PR_ASSETS_BRANCH])?;
    }

    let mut paths = Vec::new();
    for shot in shots {
        let target = dir.join(&shot.asset_path);
        let bytes = std::fs::read(&shot.source).map_err(|error| {
            assets_failed(format!("cannot read {}: {error}", shot.source.display()))
        })?;
        if std::fs::read(&target).is_ok_and(|held| held == bytes) {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| assets_failed(error.to_string()))?;
        }
        std::fs::write(&target, &bytes).map_err(|error| assets_failed(error.to_string()))?;
        git(dir, ["add", "--", shot.asset_path.as_str()])?;
        paths.push(shot.asset_path.clone());
    }
    if paths.is_empty() {
        return Ok(Committed::default());
    }

    let ids: Vec<&str> = shots.iter().map(|shot| shot.id.as_str()).collect();
    let message = format!(
        "Screenshots for the review of {repo}#{pr}: {}",
        ids.join(", ")
    );
    git(dir, ["commit", "-q", "-m", message.as_str()])?;
    git(
        dir,
        [
            "push",
            "-q",
            "origin",
            &format!("HEAD:refs/heads/{PR_ASSETS_BRANCH}"),
        ],
    )?;
    let commit = git(dir, ["rev-parse", "HEAD"])?.trim().to_string();
    Ok(Committed {
        paths,
        commit: Some(commit),
    })
}

/// Run git in `dir`, borrowing `gh`'s login for an https remote. The answer's standard output.
fn git<I, S>(dir: &Path, args: I) -> Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let args: Vec<_> = args
        .into_iter()
        .map(|arg| arg.as_ref().to_owned())
        .collect();
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "credential.helper=",
            "-c",
            "credential.helper=!gh auth git-credential",
        ])
        .args(&args)
        .output()
        .map_err(|error| assets_failed(format!("cannot run git: {error}")))?;
    if !output.status.success() {
        return Err(assets_failed(format!(
            "git {} failed: {}",
            args.first()
                .map(|arg| arg.to_string_lossy())
                .unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn assets_failed(detail: String) -> CliError {
    CliError::Assets { detail }
}

/// A directory of our own, removed when done.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "review-desk-pr-assets-{}-{}",
            std::process::id(),
            review_desk_store::now()
        ));
        std::fs::create_dir_all(&path).map_err(|error| assets_failed(error.to_string()))?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
