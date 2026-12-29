//! A review of the developer's own pull request, posted without their sign-off -- DEV-2124.
//!
//! **Whether it is one is not decided here.** Only GitHub says that, and the posting code asks
//! it twice. This is what else has to hold when nobody reads the draft before it goes out, and
//! how the record says that nobody did.

use std::sync::LazyLock;

use regex::Regex;
use rusqlite::params;
use serde_json::Value;

use crate::entities::shown::{sha256_hex, shown_of};
use crate::error::{Result, StoreError};
use crate::evidence::find_secrets;
use crate::model::{
    Draft, DraftShown, DraftStatus, DraftThread, ReviewEvent, ReviewLayerName, ReviewLayerState,
};
use crate::{same_commit, Store};

/// What layer 6 says of a self-review that is up.
pub(crate) const SELF_REVIEW_DETAIL: &str = "posted as a self-review, without a sign-off";

impl Store {
    /// Keep what a session has just written: the commit it was for, and a hash of all it posts.
    pub(crate) fn record_as_written(&self, review_id: i64) -> Result<()> {
        let written = shown_hash(&self.draft_shown(review_id)?);
        self.conn.execute(
            "UPDATE drafts
                SET written_sha256 = ?2,
                    written_at_head = (SELECT head_sha FROM reviews WHERE id = ?1)
              WHERE review_id = ?1",
            params![review_id, written],
        )?;
        Ok(())
    }

    /// The draft of a self-review as it can go out now, or the refusal.
    pub(crate) fn self_review_now(&self, review_id: i64) -> Result<(Draft, DraftShown)> {
        let draft = self.get_draft(review_id)?;
        if draft.status != DraftStatus::Ready {
            return Err(StoreError::DraftStatus {
                review_id,
                found: draft.status,
                wanted: "only a draft that is ready is posted as a self-review",
            });
        }
        let stopped = |why: String| Err(StoreError::SelfReviewStopped { review_id, why });

        let threads = self.draft_threads(review_id)?;
        let now = shown_of(&draft, &threads);
        let (head, written): (Option<String>, Option<String>) = self.conn.query_row(
            "SELECT written_at_head, written_sha256 FROM drafts WHERE review_id = ?1",
            params![review_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let review = self.get_review(review_id)?;

        // Missing is not a pass: a draft from before migration 36 has neither of the two.
        let (Some(head), Some(written)) = (head, written) else {
            return stopped(
                "the record does not say for which commit its draft was written. Write the draft \
                 again, with the commit that you read and the result of the review linter"
                    .to_string(),
            );
        };
        if !same_commit(&head, &review.head_sha) {
            return stopped(format!(
                "its draft was written for commit {head} and the pull request is at {}. Look at \
                 the new commit, then write the draft again",
                review.head_sha
            ));
        }
        if written != shown_hash(&now) {
            return stopped(
                "its draft has changed since the review linter read it. Read it again, run the \
                 linter, and write the draft with the result"
                    .to_string(),
            );
        }
        if self.draft_body_is_stale(review_id)? {
            return stopped(
                "its text no longer matches its findings. Read them again, then write the draft \
                 again"
                    .to_string(),
            );
        }
        match draft.lint.passes {
            Some(true) => {}
            Some(false) => {
                return stopped(
                    "the review linter did not pass. Repair what it names, then write the draft \
                     again"
                        .to_string(),
                )
            }
            None => {
                return stopped(
                    "its draft has no result of the review linter. Run it, then write the draft \
                     with the result"
                        .to_string(),
                )
            }
        }
        if let Some(found) = private_text(&draft.body, &threads) {
            return stopped(format!(
                "{found}. Take it out and write the draft again, or ask the user to sign it off"
            ));
        }
        Ok((draft, now))
    }

    /// What the developer signed off on their own pull request is up, as the comment that it was
    /// sent as: GitHub takes nothing else from the author. Inside the caller's transaction.
    pub(crate) fn was_a_comment(&self, review_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE drafts SET event = ?2 WHERE review_id = ?1 AND status = ?3",
            params![review_id, ReviewEvent::Comment, DraftStatus::Posted],
        )?;
        Ok(())
    }

    /// The self-review is on GitHub. **No approver and no time of approval are written**, here
    /// or anywhere, so that it never reads as one the developer signed off.
    pub(crate) fn record_self_review(&self, review_id: i64, github_review_id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE drafts
                SET status = ?2, event = ?3, self_review = 1, posted_at = ?4, updated_at = ?4
              WHERE review_id = ?1",
            params![
                review_id,
                DraftStatus::Posted,
                ReviewEvent::Comment,
                self.now()
            ],
        )?;
        self.conn.execute(
            "UPDATE reviews SET github_review_id = ?2 WHERE id = ?1",
            params![review_id, github_review_id],
        )?;
        self.set_review_layer(
            review_id,
            ReviewLayerName::Draft.number(),
            ReviewLayerState::Done,
            Some(SELF_REVIEW_DETAIL),
        )?;
        self.await_the_harvest(review_id)?;
        self.mark_review_active(review_id)
    }
}

/// One hash over all that posts. Not over the revision, which says how often it changed.
fn shown_hash(shown: &DraftShown) -> String {
    sha256_hex(format!("{}\n{}", shown.body_sha256, shown.threads_sha256).as_bytes())
}

/// What a text for GitHub must not hold when nobody reads it first.
///
/// **Fixed shapes only, and no names**: this repository is public. It finds what these shapes
/// describe and nothing more, so it does not replace a person's look.
static PRIVATE: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        (
            "a path on this computer",
            // Before the first slash: nothing, a sign, a compiler's `-I`, or the start of an
            // address that opens a file. A folder's name there makes it a path in the code.
            r"(?:^|[^\w./]|(?:^|[^\w./])-[A-Za-z]|file:/{0,2}|://(?:file|localhost)|/System/Volumes/Data)/+(?:Users|home|Volumes)/+[A-Za-z0-9_.]",
        ),
        (
            "a path on this computer",
            r"(?i)(?:^|[^a-z0-9])[a-z]:[\\/]+Users[\\/]+[a-z0-9_.]",
        ),
        (
            "a link to a Claude session",
            r"(?i)claude\.ai/code/session_|claude-session:",
        ),
        (
            "an address in a private network",
            r"\b(?:10\.\d{1,3}|192\.168|172\.(?:1[6-9]|2\d|3[01]))\.\d{1,3}\.\d{1,3}\b",
        ),
        (
            "an address in a private network",
            r"(?i)(?:^|[^\w:])(?:f[cd][0-9a-f]{2}|fe[89ab][0-9a-f])(?::[0-9a-f]{0,4}){2,7}(?:$|[^\w:])",
        ),
        (
            "the name of a computer in a private network",
            r"(?i)(?:^|[^\w.-])[a-z0-9][\w-]*(?:\.[a-z0-9-]+)*\.local(?:$|[^\w.-]|\.(?:\W|$))",
        ),
    ]
    .into_iter()
    .map(|(what, pattern)| (what, Regex::new(pattern).expect("a valid pattern")))
    .collect()
});

/// The first private thing in what would be posted: what it is and where, never the text.
fn private_text(body: &str, threads: &[DraftThread]) -> Option<String> {
    let comments = threads.iter().map(|thread| {
        (
            format!("the comment on F{}", thread.finding_seq),
            &*thread.body,
        )
    });
    std::iter::once(("the review's text".to_string(), body))
        .chain(comments)
        .find_map(|(place, text)| {
            text.lines().enumerate().find_map(|(at, line)| {
                let shape = PRIVATE
                    .iter()
                    .find(|(_, pattern)| pattern.is_match(line))
                    .map(|(what, _)| (*what).to_string());
                let secret = || {
                    find_secrets(&Value::String(line.to_string()))
                        .into_iter()
                        .next()
                        .map(|found| found.what)
                };
                shape
                    .or_else(secret)
                    .map(|what| format!("line {} of {place} has {what}", at + 1))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_things_are_found_with_their_line_and_never_repeated() {
        for (text, what) in [
            ("see /Users/someone/code/x.rs", "a path on this computer"),
            ("`/Volumes/Disk/tmp`", "a path on this computer"),
            ("[log](file:///home/someone/log)", "a path on this computer"),
            (
                "https://claude.ai/code/session_01abc",
                "a link to a Claude session",
            ),
            ("Claude-Session: x", "a link to a Claude session"),
            (
                "ran on 192.168.1.20:8080",
                "an address in a private network",
            ),
            ("at 172.20.0.3.", "an address in a private network"),
            (
                "http://my-mac.local:3000",
                "the name of a computer in a private network",
            ),
            (
                "on my-mac.local.",
                "the name of a computer in a private network",
            ),
            ("cc -I/Users/someone/include", "a path on this computer"),
            ("-L/Users/someone/lib", "a path on this computer"),
            ("-/Users/someone/old.rs", "a path on this computer"),
            ("path=/Users/someone/x", "a path on this computer"),
            ("/Users//someone", "a path on this computer"),
            (
                "vscode://file/Users/someone/x.rs",
                "a path on this computer",
            ),
            (
                "file://localhost/Users/someone/x",
                "a path on this computer",
            ),
            ("file:/Users/someone/x", "a path on this computer"),
            (
                "/System/Volumes/Data/Users/someone/x",
                "a path on this computer",
            ),
            (r"C:\Users\someone\x", "a path on this computer"),
            ("at fd12:3456:789a::1", "an address in a private network"),
            ("http://[fe80::1]:80", "an address in a private network"),
            (
                "**my-mac.local**",
                "the name of a computer in a private network",
            ),
            (
                "|my-mac.local|",
                "the name of a computer in a private network",
            ),
            (
                "host=my-mac.local",
                "the name of a computer in a private network",
            ),
            (
                "[my-mac.local]",
                "the name of a computer in a private network",
            ),
        ] {
            assert_eq!(
                private_text(&format!("Fine.\n{text}"), &[]),
                Some(format!("line 2 of the review's text has {what}")),
                "{text}"
            );
        }
    }

    #[test]
    fn what_a_review_says_about_code_is_not_private() {
        for text in [
            "`app/Users/Create.php` and `src/home/index.ts`",
            "GET /api/Users/12",
            "`.env.local` and `settings.local.json`",
            "`self.local_name` is read twice, says https://example.test/x",
            "version 1.10.2 and 172.40.1.1 and 8.8.8.8",
            "the store at /Users/<name>/.review-desk",
            "https://example.test/Users/12",
            "the colour fade::red, at fd12:40",
            "a.local-first store and x.localhost",
        ] {
            assert_eq!(private_text(text, &[]), None, "{text}");
        }
    }
}
