//! Reading GitHub, which this server does for two things and never writes to.
//!
//! `POST /reviews` resolves what the caller did not supply — the head commit, the title and
//! the changed-line count, which arrive in one response. And a review is asked whose pull
//! request it is of (DEV-2124), so that the page can call a self-review one and offer only a
//! comment for it. **What may be posted is not decided from that**: `review-desk post` asks
//! GitHub itself. The reads go through `crates/harvest`'s `GitHub` trait, which has only
//! read-only methods and has no write in it — so "this server never posts to GitHub" is a
//! property of the type the server depends on, not a promise in a comment. (The one GitHub
//! write, `review-desk post`, is a command, and does not go through the server.)
//!
//! The reader is injected rather than constructed here, which is what lets the tests run
//! with no network: `harvest::recorded::Recorded` replays responses captured off a real
//! pull request and counts its calls, so a test can assert that GitHub was *not* read.
//!
//! It sits behind a mutex because `Recorded` counts calls in a `Cell` and so is `Send`
//! but not `Sync`. Serialising GitHub reads costs this server little — there is one
//! developer, and an answer about whose a pull request is serves for a minute — and the
//! alternative would be to make the test double thread-safe for the benefit of production
//! code that does not need it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use review_desk_harvest::{GitHub, Whose};

use crate::error::{ApiError, Code};

/// How long an answer about whose a pull request is serves. Short, because `gh` can be signed
/// in as somebody else at any time.
const WHOSE_SERVES: Duration = Duration::from_secs(60);

/// The answers there are, by repository and pull request, with when they came.
type Answers = HashMap<(String, i64), (Instant, Whose)>;

/// The GitHub reads this server makes.
#[derive(Clone)]
pub struct Github {
    reader: Arc<Mutex<Box<dyn GitHub + Send>>>,
    whose: Arc<Mutex<Answers>>,
}

impl std::fmt::Debug for Github {
    // `GitHub` implementors are not required to be `Debug`, and the crate denies missing
    // `Debug` implementations, so this names the type without reaching into it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Github { reader: <dyn GitHub> }")
    }
}

impl Github {
    /// Read GitHub through this reader.
    pub fn new(reader: impl GitHub + Send + 'static) -> Self {
        Github {
            reader: Arc::new(Mutex::new(Box::new(reader))),
            whose: Arc::default(),
        }
    }

    /// Whose a pull request is, or why GitHub did not say. **For the page only.** A failure is
    /// not kept, so the next question is asked again.
    pub fn whose(&self, repo: &str, pr: i64) -> Result<Whose, String> {
        if let Some(whose) = self.still_serves(repo, pr) {
            return Ok(whose);
        }
        let reader = self
            .reader
            .lock()
            .map_err(|_| "a failed request left the GitHub reader unusable".to_string())?;
        // Another page may have asked while this one waited for the reader.
        if let Some(whose) = self.still_serves(repo, pr) {
            return Ok(whose);
        }
        let whose = reader.whose(repo, pr).map_err(|error| error.to_string())?;
        if let Ok(mut answers) = self.whose.lock() {
            answers.insert((repo.to_string(), pr), (Instant::now(), whose.clone()));
        }
        Ok(whose)
    }

    /// Whose a pull request is, if a page has just asked. **It never asks GitHub**, which can
    /// take longer than a page waits, so a sign-off can use it.
    pub fn still_serves(&self, repo: &str, pr: i64) -> Option<Whose> {
        let answers = self.whose.lock().ok()?;
        let (at, whose) = answers.get(&(repo.to_string(), pr))?;
        (at.elapsed() < WHOSE_SERVES).then(|| whose.clone())
    }

    /// What one read of a pull request tells this server.
    ///
    /// Three facts, because they arrive in one response and the screen needs all three: a
    /// review with no head commit cannot be deduplicated, and a review with no title has
    /// nothing for the Inbox to list it under.
    ///
    /// Every failure is `github_unavailable`: `gh` missing, `gh` logged out, the pull
    /// request unreachable. The contract keeps that code apart from `store_unavailable`
    /// because it is the developer's environment rather than their request or a broken
    /// Review Desk, and the screen can then say which it was and offer the link again.
    pub fn pull_request(&self, repo: &str, pr: i64) -> Result<ResolvedPullRequest, ApiError> {
        let reader = self.reader.lock().map_err(|_| ApiError {
            code: Code::StoreUnavailable,
            message: "a failed request left the GitHub reader unusable".to_string(),
            field: None,
            expected: None,
        })?;

        let read = reader.pull_request(repo, pr).map_err(ApiError::from)?;
        Ok(ResolvedPullRequest {
            head_sha: read.head_sha,
            title: read.title,
            changed_lines: read.changed_lines,
        })
    }
}

/// What `POST /reviews` resolves from a pasted link.
///
/// A narrowing of the harvester's `PullRequest`, deliberately: that type also carries the
/// merge state and the author, which this server records nothing about. Naming the three
/// fields it does use keeps the handler from growing a dependency on the other two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPullRequest {
    /// The head commit the review is of.
    pub head_sha: String,
    /// The pull request's title, if GitHub sent one.
    pub title: Option<String>,
    /// Additions plus deletions, if GitHub sent both.
    pub changed_lines: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_about_whose_it_is_serves_for_a_minute() {
        let github = Github::new(review_desk_harvest::recorded::Recorded::nothing());
        for (age, serves) in [(0, true), (55, true), (61, false), (3600, false)] {
            let whose = Whose {
                head_sha: "9535132".to_string(),
                author: None,
                account: None,
                viewer_did_author: false,
            };
            let at = Instant::now()
                .checked_sub(Duration::from_secs(age))
                .expect("this computer has been on for an hour");
            github
                .whose
                .lock()
                .unwrap()
                .insert(("acme/portal".to_string(), 7), (at, whose));
            assert_eq!(
                github.still_serves("acme/portal", 7).is_some(),
                serves,
                "after {age} seconds"
            );
        }
    }
}
