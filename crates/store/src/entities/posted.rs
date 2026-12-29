//! Posting a review through Review Desk, and the record of each attempt — DEV-1347.
//!
//! **Three steps, and the record comes first.** [`Store::begin_post`] checks that the draft
//! is still what the developer approved, makes the salt and the tag, and commits a `pending`
//! row — all before anything is sent. The caller then makes the one GitHub call, and reports
//! it with [`Store::finish_post`] or [`Store::fail_post`]. A crash between the two leaves the
//! row `pending`, and a `pending` row refuses the next post: not knowing whether a review
//! went up is a reason not to send it again.
//!
//! **Nothing here signs anything off.** A post needs a draft the developer has already
//! approved in the dashboard, and refuses one that has changed since; it never approves. The
//! one exception is a review of the developer's own pull request, which goes out as a comment
//! and is recorded as not signed off: [`super::self_review`] (DEV-2124).

use std::io::Read;

use rusqlite::{params, OptionalExtension, Row, Transaction, TransactionBehavior};

use crate::entities::shown::shown_of;
use crate::error::{Result, StoreError};
use crate::model::{
    Draft, DraftShown, DraftStatus, DraftThread, PostBasis, PostedTag, PostedTagStatus, Review,
    ReviewEvent, TagReading, Timestamp,
};
use crate::tag::{
    self, ApprovalStatement, Tag, APPROVAL_SCHEMA, SELF_REVIEW_SCHEMA, TAG_MAX_BYTES,
};
use crate::Store;

const COLUMNS: &str = "id, review_id, github_review_id, status, statement, statement_hmac, \
                       line_hmac, go_ahead_line, go_ahead_at, session_id, basis, install_id, \
                       created_at, posted_at, failure";

/// What the session says about the go-ahead it is posting on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostRequest {
    /// The session posting.
    pub session_id: String,
    /// The line the developer typed to say go ahead, if the session has it.
    pub go_ahead_line: Option<String>,
    /// When they typed it.
    pub go_ahead_at: Option<Timestamp>,
    /// Whose word the post rests on. The caller decides it, from Allele, and falls to
    /// [`PostBasis::Desk`] on anything short of a confirmation.
    pub basis: PostBasis,
    /// GitHub says that the account that posts opened the pull request (DEV-2124). Only the
    /// posting code sets it, from GitHub's own answer, and asks again before it sends.
    ///
    /// Then a draft that is ready goes out without a sign-off, and whatever goes out is a
    /// comment.
    pub own_pull_request: bool,
}

/// A post recorded and not yet sent: everything the one GitHub call needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPost {
    /// The `posted_tags` row to report the outcome against.
    pub tag_id: i64,
    pub review: Review,
    pub event: ReviewEvent,
    /// The approved body with the tag at its end — what is sent, byte for byte.
    pub body: String,
    pub threads: Vec<DraftThread>,
    /// The tag alone, as it ends `body`.
    pub tag: String,
}

impl PendingPost {
    /// Whether what is sent — the body or a thread — links `url`. `post` commits a
    /// screenshot only when it does, so the branch never gains an image the signed-off
    /// review does not show (DEV-1554).
    pub fn body_carries(&self, url: &str) -> bool {
        self.body.contains(url) || self.threads.iter().any(|thread| thread.body.contains(url))
    }
}

impl Store {
    /// This database's install id: random, written once by migration 25.
    pub fn install_id(&self) -> Result<String> {
        Ok(self.conn.query_row(
            "SELECT install_id FROM installation WHERE id = 1",
            [],
            |row| row.get(0),
        )?)
    }

    /// Record a post of this review's approved draft, and hand back what to send.
    ///
    /// Refused, having written nothing, unless the draft is `approved` and is still the
    /// draft that was approved — the same body, the same threads, the same revision. Refused
    /// too while an earlier attempt is `pending`. A `failed` attempt does not stand in the
    /// way: it is known not to have gone up.
    pub fn begin_post(&self, review_id: i64, request: &PostRequest) -> Result<PendingPost> {
        let session_id = request.session_id.trim();
        if session_id.is_empty() {
            return Err(StoreError::InvalidValue {
                field: "session_id",
                value: String::new(),
                expected: "the id of the session posting the review".to_string(),
            });
        }
        let line = request
            .go_ahead_line
            .as_deref()
            .map(tag::normalise_line)
            .filter(|line| !line.is_empty());

        let salt = salt()?;

        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        self.refuse_if_dismissed(review_id, "posting its draft")?;

        let self_review =
            request.own_pull_request && self.get_draft(review_id)?.status == DraftStatus::Ready;
        let (draft, approved) = if self_review {
            self.refuse_if_sent(review_id)?;
            self.self_review_now(review_id)?
        } else {
            self.approved_now(review_id)?
        };
        self.refuse_if_in_flight(review_id)?;

        // The hand-over holds the last two lines: an approved body its blocks no longer
        // compose to is refused there, and the threads are composed there.
        let handover = if self_review {
            self.handed_over(draft.clone())?
        } else {
            self.draft_handover(review_id)?
        };

        // **And the hand-over is exactly what was compared.** It is read in the same
        // transaction, so nothing can have written between; checked anyway, because the body
        // and comments it carries are what the POST sends, and the hash is only worth what it
        // was taken over.
        if shown_of(&handover.draft, &handover.threads) != approved {
            return Err(StoreError::ShownMoved {
                what: "draft",
                review_id,
                moved: "what would be sent is not what was compared, so nothing was posted"
                    .to_string(),
            });
        }

        let review = handover.review;
        // **Every comment is pinned to the head, so every line must have been counted on it.**
        // A line with no recorded commit is let through, as the hand-over lets it through:
        // nothing backfills the column, and refusing every older finding would refuse every
        // post. One recorded on another commit is the case that can land silently wrong.
        if let Some(thread) = handover.threads.iter().find(|thread| {
            thread
                .line_sha
                .as_deref()
                .is_some_and(|sha| !sha.is_empty() && !same_commit(sha, &review.head_sha))
        }) {
            return Err(StoreError::ThreadOffHead {
                review_id,
                finding_seq: thread.finding_seq,
                line_sha: thread.line_sha.clone().unwrap_or_default(),
                head_sha: review.head_sha.clone(),
            });
        }
        let (event, basis) = if self_review {
            (ReviewEvent::Comment, PostBasis::SelfReview)
        } else {
            let event = handover.draft.event.ok_or(StoreError::DraftStatus {
                review_id,
                found: draft.status,
                wanted: "an approved draft with the event it is to be posted as",
            })?;
            let event = match request.own_pull_request {
                true => ReviewEvent::Comment,
                false => event,
            };
            // A draft that was signed off is never kept as one that was not.
            let basis = match request.basis {
                PostBasis::SelfReview => PostBasis::Desk,
                basis => basis,
            };
            (event, basis)
        };
        // Nobody gave a go-ahead for a self-review, whatever the session brought along.
        let line = line.filter(|_| !self_review);
        let go_ahead_at = request.go_ahead_at.filter(|_| !self_review);

        let statement = statement_of(&review, basis, event, request.own_pull_request, approved);

        let install_id = self.install_id()?;
        let tag = Tag {
            install: install_id.clone(),
            basis,
            statement_hmac: tag::statement_hmac(&salt, &statement),
            line_hmac: line.as_deref().map(|line| tag::line_hmac(&salt, line)),
        };
        let rendered = tag.render();
        debug_assert!(rendered.len() <= TAG_MAX_BYTES);
        let body = tag::tagged_body(&handover.draft.body, &tag);
        // **What is sent must read back as this tag and no other.** A body that already holds
        // something parsing as a tag would post as two, and be rejected on the way back.
        if tag::parse(&body) != Ok(Some(tag.clone())) {
            return Err(StoreError::InvalidValue {
                field: "body",
                value: "a body that already carries a review-desk:posted tag".to_string(),
                expected: "a body with no tag of its own; the post adds the one tag".to_string(),
            });
        }

        let at = self.now();
        self.conn.execute(
            "INSERT INTO posted_tags
                 (review_id, status, salt, statement, statement_hmac, line_hmac, go_ahead_line,
                  go_ahead_at, session_id, basis, install_id, created_at)
             VALUES (?1, 'pending', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                review_id,
                salt.as_slice(),
                statement,
                tag.statement_hmac,
                tag.line_hmac,
                line,
                go_ahead_at,
                session_id,
                basis,
                install_id,
                at,
            ],
        )?;
        let tag_id = self.conn.last_insert_rowid();

        self.mark_review_active(review_id)?;
        tx.commit()?;

        Ok(PendingPost {
            tag_id,
            body,
            review,
            event,
            threads: handover.threads,
            tag: rendered,
        })
    }

    /// Refuse when a version of this draft is on GitHub, or may be. **Asked before any refusal
    /// that would say that nothing was posted**, because that would then be untrue.
    pub fn refuse_if_sent(&self, review_id: i64) -> Result<()> {
        self.refuse_if_older_on_github(review_id, "posting its draft")?;
        self.refuse_if_in_flight(review_id)
    }

    /// Refuse while an earlier attempt has no answer yet.
    fn refuse_if_in_flight(&self, review_id: i64) -> Result<()> {
        match self.pending_post(review_id)? {
            None => Ok(()),
            Some(earlier) => Err(StoreError::PostInFlight {
                review_id,
                tag_id: earlier.id,
                since: earlier.created_at,
            }),
        }
    }

    /// The approved draft and what was approved, or the refusal when the draft is not approved
    /// or is not what was approved any more.
    fn approved_now(&self, review_id: i64) -> Result<(Draft, DraftShown)> {
        let draft = self.get_draft(review_id)?;
        if draft.status != DraftStatus::Approved {
            return Err(StoreError::DraftStatus {
                review_id,
                found: draft.status,
                wanted: "only a draft the developer approved in the dashboard is posted",
            });
        }

        // **A sign-off given before migration 24 recorded nothing it was of**, and cannot be
        // posted on the strength of one. Sending it back clears it; the session writes the
        // draft ready again, and the developer approves what they are shown.
        let approved = draft
            .approved_shown
            .clone()
            .ok_or(StoreError::DraftStatus {
                review_id,
                found: draft.status,
                wanted: "a draft approved since Review Desk records what was approved. Send it \
                         back and approve it again",
            })?;

        // **What was approved, compared with what is held now** — before the hand-over's own
        // refusals, so a draft that moved since its sign-off says so. Hashed with `shown_of`
        // over the draft read in this transaction and its threads.
        let now = shown_of(&draft, &self.draft_threads(review_id)?);
        let mut moved = Vec::new();
        if now.draft_rev != approved.draft_rev {
            moved.push(format!(
                "it is revision {} and revision {} was approved",
                now.draft_rev, approved.draft_rev
            ));
        }
        if now.body_sha256 != approved.body_sha256 {
            moved.push("the body is not the one approved".to_string());
        }
        if now.threads_sha256 != approved.threads_sha256 {
            moved.push("the comments on the code are not the ones approved".to_string());
        }
        if !moved.is_empty() {
            return Err(StoreError::ShownMoved {
                what: "draft",
                review_id,
                moved: format!(
                    "it is not the draft that was approved ({}), so nothing was posted",
                    moved.join("; ")
                ),
            });
        }
        Ok((draft, approved))
    }

    /// The statement of `attempt` as the record gives it now, or the refusal.
    fn statement_now(&self, attempt: &PostedTag) -> Result<String> {
        let review_id = attempt.review_id;
        // A self-review that the developer signs off meanwhile is held to that approval.
        let (draft, approved) = if attempt.basis == PostBasis::SelfReview
            && self.get_draft(review_id)?.status == DraftStatus::Ready
        {
            self.self_review_now(review_id)?
        } else {
            self.approved_now(review_id)?
        };
        if draft.status == DraftStatus::Ready {
            let review = self.get_review(review_id)?;
            let event = ReviewEvent::Comment;
            return Ok(statement_of(&review, attempt.basis, event, true, approved));
        }
        let event = draft.event.ok_or(StoreError::DraftStatus {
            review_id,
            found: draft.status,
            wanted: "an approved draft with the event it is to be posted as",
        })?;
        let own = tag::is_own_pull_request(&attempt.statement);
        let event = if own { ReviewEvent::Comment } else { event };
        let review = self.get_review(review_id)?;
        Ok(statement_of(&review, attempt.basis, event, own, approved))
    }

    /// The last look before an attempt is sent (DEV-2072): whether the approval it was made
    /// from is still the one in force. The uploads and the question to GitHub can take a
    /// minute, and the developer can take the approval back in it.
    ///
    /// `false` when another approval is in force now, for a changed draft or another commit.
    /// The refusal when none is.
    pub fn still_approved(&self, attempt: &PostedTag) -> Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        self.refuse_if_dismissed(attempt.review_id, "posting its draft")?;
        let now = self.statement_now(attempt)?;
        tx.commit()?;
        Ok(now == attempt.statement)
    }

    /// GitHub accepted the post: record the review it became, and mark the draft posted.
    ///
    /// **Only the draft that was sent.** When its approval ended meanwhile, the review is
    /// recorded as being on GitHub and the draft is left as it is, so that a newer text never
    /// counts as posted. [`Store::older_on_github`] is then true of the round.
    ///
    /// One transaction, so the tag row and the draft cannot disagree about whether the
    /// review went up.
    pub fn finish_post(&self, tag_id: i64, github_review_id: &str) -> Result<PostedTag> {
        let github_review_id = github_review_id.trim();
        if github_review_id.is_empty() {
            return Err(StoreError::InvalidValue {
                field: "github_review_id",
                value: String::new(),
                expected: "the id of the review posted on GitHub".to_string(),
            });
        }

        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let row = self.pending_tag(tag_id)?;
        self.conn.execute(
            "UPDATE posted_tags SET status = 'posted', github_review_id = ?2, posted_at = ?3
             WHERE id = ?1",
            params![tag_id, github_review_id, self.now()],
        )?;
        let is_what_was_sent = match self.statement_now(&row) {
            Ok(now) => now == row.statement,
            // Reported by hand meanwhile: the same review is no news, another one is refused.
            Err(StoreError::DraftStatus {
                found: DraftStatus::Posted,
                ..
            }) => true,
            Err(error) if error.is_refusal() => false,
            Err(error) => return Err(error),
        };
        if is_what_was_sent && self.get_draft(row.review_id)?.status == DraftStatus::Ready {
            self.record_self_review(row.review_id, github_review_id)?;
        } else if is_what_was_sent {
            self.record_posted(row.review_id, github_review_id)?;
            if tag::is_own_pull_request(&row.statement) {
                self.was_a_comment(row.review_id)?;
            }
        } else {
            self.conn.execute(
                "UPDATE reviews SET github_review_id = ?2 WHERE id = ?1",
                params![row.review_id, github_review_id],
            )?;
            self.mark_review_active(row.review_id)?;
        }
        tx.commit()?;
        self.get_posted_tag(tag_id)
    }

    /// The GitHub call failed: nothing went up, and the review may be posted again.
    pub fn fail_post(&self, tag_id: i64, failure: &str) -> Result<PostedTag> {
        let failure = match failure.trim() {
            "" => "the call failed and said nothing",
            failure => failure,
        };
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        self.pending_tag(tag_id)?;
        self.conn.execute(
            "UPDATE posted_tags SET status = 'failed', failure = ?2 WHERE id = ?1",
            params![tag_id, failure],
        )?;
        tx.commit()?;
        self.get_posted_tag(tag_id)
    }

    /// The attempt still in flight for this review, if there is one.
    pub fn pending_post(&self, review_id: i64) -> Result<Option<PostedTag>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM posted_tags WHERE review_id = ?1 AND status = 'pending'"
                ),
                params![review_id],
                row_to_posted_tag,
            )
            .optional()?)
    }

    /// One attempt, by its id.
    pub fn get_posted_tag(&self, tag_id: i64) -> Result<PostedTag> {
        self.conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM posted_tags WHERE id = ?1"),
                params![tag_id],
                row_to_posted_tag,
            )
            .optional()?
            .ok_or(StoreError::NotFound {
                entity: "posted tag",
                id: tag_id.to_string(),
            })
    }

    /// Every attempt to post this review, oldest first.
    pub fn posted_tags(&self, review_id: i64) -> Result<Vec<PostedTag>> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {COLUMNS} FROM posted_tags WHERE review_id = ?1 ORDER BY id"
        ))?;
        let rows = statement.query_map(params![review_id], row_to_posted_tag)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What a review body read back from GitHub says about how it was posted.
    ///
    /// **Held means the HMAC is recomputed, not merely found.** A tag is held when this
    /// database wrote it — the same install id — and a row it holds, keyed with that row's
    /// salt over that row's statement, gives the tag's `statement` and `basis`. Anything
    /// short of that is "this Mac has no record of it".
    pub fn read_tag(&self, body: &str) -> Result<TagReading> {
        let tag = match tag::parse(body) {
            Ok(Some(tag)) => tag,
            Ok(None) => return Ok(TagReading::NoTag),
            Err(reason) => return Ok(TagReading::Rejected { reason }),
        };
        if tag.install != self.install_id()? {
            return Ok(TagReading::NotHeld);
        }

        let mut statement = self.conn.prepare(
            "SELECT review_id, salt, statement, basis, line_hmac FROM posted_tags
             WHERE statement_hmac = ?1 AND status IN ('posted', 'pending')",
        )?;
        let rows = statement.query_map(params![tag.statement_hmac], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, PostBasis>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        for row in rows {
            let (review_id, salt, held, basis, line_hmac) = row?;
            if tag::statement_hmac(&salt, &held) == tag.statement_hmac
                && basis == tag.basis
                && line_hmac == tag.line_hmac
            {
                return Ok(TagReading::Held { basis, review_id });
            }
        }
        Ok(TagReading::NotHeld)
    }

    /// The attempt, which must still be `pending`.
    fn pending_tag(&self, tag_id: i64) -> Result<PostedTag> {
        let row = self.get_posted_tag(tag_id)?;
        if row.status != PostedTagStatus::Pending {
            return Err(StoreError::InvalidValue {
                field: "posted_tag_status",
                value: row.status.to_string(),
                expected: "pending: only an attempt still in flight has an outcome to report"
                    .to_string(),
            });
        }
        Ok(row)
    }
}

/// The approval statement, as the bytes that are kept and signed.
fn statement_of(
    review: &Review,
    basis: PostBasis,
    event: ReviewEvent,
    own_pull_request: bool,
    approved: DraftShown,
) -> String {
    ApprovalStatement {
        schema: match basis {
            PostBasis::SelfReview => SELF_REVIEW_SCHEMA,
            PostBasis::Typed | PostBasis::Desk => APPROVAL_SCHEMA,
        },
        review_id: review.id,
        repo: review.repo.clone(),
        pr: review.pr,
        head_sha: review.head_sha.clone(),
        round: review.round,
        event,
        body_sha256: approved.body_sha256,
        threads_sha256: approved.threads_sha256,
        draft_rev: approved.draft_rev,
        own_pull_request,
    }
    .canonical()
}

/// Whether two commits are the same one, when either may be abbreviated.
///
/// The rule `same_commit` in `crates/cli/src/commands/draft.rs` states, for the same pair:
/// a case-insensitive prefix match on the shorter, and blank matches nothing.
pub fn same_commit(one: &str, two: &str) -> bool {
    let shortest = one.len().min(two.len());
    shortest > 0
        && one
            .get(..shortest)
            .zip(two.get(..shortest))
            .is_some_and(|(one, two)| one.eq_ignore_ascii_case(two))
}

/// 32 bytes from the operating system.
///
/// `/dev/urandom` rather than a crate, as the server's sign-in token does it: it is the
/// operating system's own generator, and a salt has no need of anything else.
fn salt() -> Result<[u8; 32]> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .map_err(StoreError::NoRandomness)?;
    Ok(bytes)
}

fn row_to_posted_tag(row: &Row<'_>) -> rusqlite::Result<PostedTag> {
    Ok(PostedTag {
        id: row.get("id")?,
        review_id: row.get("review_id")?,
        github_review_id: row.get("github_review_id")?,
        status: row.get("status")?,
        statement: row.get("statement")?,
        statement_hmac: row.get("statement_hmac")?,
        line_hmac: row.get("line_hmac")?,
        go_ahead_line: row.get("go_ahead_line")?,
        go_ahead_at: row.get("go_ahead_at")?,
        session_id: row.get("session_id")?,
        basis: row.get("basis")?,
        install_id: row.get("install_id")?,
        created_at: row.get("created_at")?,
        posted_at: row.get("posted_at")?,
        failure: row.get("failure")?,
    })
}
