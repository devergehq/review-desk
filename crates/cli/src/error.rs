//! What the command line can fail with, and which exit code that is.
//!
//! The store already separates a refused request from a broken Review Desk. This adds
//! the one failure the store cannot have an opinion on: input the caller supplied that
//! could not be used. A `--file` that is not there is the caller's mistake, not Review
//! Desk being unable to run, so it is a refusal.

use std::fmt;

use review_desk_harvest::HarvestError;
use review_desk_store::{StoreError, TakenReview};
use serde_json::{json, Value};

/// The command line's result.
pub type Result<T> = std::result::Result<T, CliError>;

/// Everything a command can fail with.
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// The store refused the request, or could not run.
    #[error(transparent)]
    Store(#[from] StoreError),

    /// Somebody else has the review that was to be taken -- DEV-2002. A refusal, so that a
    /// caller that looks only at the exit code starts nothing.
    #[error("nothing was taken: review {} is taken by {}, {}", .0.review.id, .0.taken.by_whom(), .0.taken.agent())]
    Held(Box<TakenReview>),

    /// The harvester refused, or could not read GitHub. An absent or logged-out `gh`
    /// arrives here, and is Review Desk unable to run rather than a refusal.
    #[error(transparent)]
    Harvest(#[from] HarvestError),

    /// Input the caller supplied could not be used: an unreadable file, a document that
    /// is not JSON, a field that is not understood, or a flag the command needs.
    #[error("{what}: {detail}")]
    BadInput { what: String, detail: String },

    /// A record on the database could not be turned into JSON. Nothing a caller did
    /// causes this, so it is Review Desk being broken rather than a refusal.
    #[error("cannot turn the record into JSON: {0}")]
    Json(#[from] serde_json::Error),

    /// The review's screenshots could not be committed to `pr-assets` (DEV-1554). Nothing
    /// was posted: the commit comes before the review is sent.
    #[error("the screenshots were not committed to pr-assets, so nothing was posted: {detail}")]
    Assets { detail: String },

    /// A self-review did not go out, and its screenshots could not be taken off the branch again
    /// (DEV-2124).
    #[error(
        "{why}. Its screenshots are still on the pr-assets branch, because taking them back \
         failed: {detail}"
    )]
    PicturesLeft { why: String, detail: String },

    /// Uploading the screenshots left too little of the attempt's time to send the review.
    /// Nothing was posted (DEV-2082).
    #[error("uploading the screenshots took too long, so the review was not sent")]
    TooLate,

    /// GitHub did not say in time at which commit the pull request is. Nothing was posted
    /// (DEV-2072).
    #[error("GitHub did not say whether the pull request has a new commit")]
    HeadUnknown,

    /// Another draft was approved while this one was being prepared. Nothing was posted.
    #[error("the user approved another version of the draft while this one was being prepared")]
    ApprovedAnew,

    /// GitHub did not say whose pull request it is, so it counts as somebody else's, and the
    /// draft is not signed off (DEV-2124). Nothing was posted.
    #[error(
        "GitHub did not say whether this is the user's own pull request ({why}), so it counts as \
         somebody else's, and the user has not signed the draft off"
    )]
    WhoseUnknown { why: String },

    /// The draft is not signed off, and the call came from a Mac that may not sign off. That Mac
    /// cannot post a self-review without a sign-off either. Nothing was posted.
    #[error(
        "the user has not signed the draft off, and it was to be posted from a Mac that may not \
         sign off. Such a Mac posts nothing without a sign-off, not even a review of the user's \
         own pull request"
    )]
    NotSignedOff,

    /// It was the user's own pull request when the post began, and directly before the send
    /// GitHub no longer said so. Nothing was posted (DEV-2124).
    #[error(
        "GitHub no longer says that the account that posts opened this pull request, so it counts \
         as somebody else's"
    )]
    NotOwnAnyMore,

    /// A self-review is on GitHub, and its draft changed while it was being sent (DEV-2124).
    #[error(
        "the review is on GitHub: {link}. {} while it was being sent, too late to stop it. This \
         round cannot be posted again. Edit the review on GitHub, or wait for another commit, \
         which starts a new round",
        how_it_changed(.by_a_commit)
    )]
    ChangedMeanwhile { link: String, by_a_commit: bool },

    /// The review is on GitHub, and its approval ended while it was being sent.
    #[error(
        "the review is on GitHub: {link}. {} while it was being sent, too late to stop it. This \
         round cannot be posted again. Edit the review on GitHub, or wait for another commit, \
         which starts a new round",
        how_it_ended(.by_a_commit)
    )]
    ApprovalEnded { link: String, by_a_commit: bool },

    /// The review is on GitHub, and the record could not be told.
    #[error(
        "the review is on GitHub: {link}. Review Desk could not record that: {detail}. Post it \
         again after two minutes, so that it is recorded. It is not sent twice"
    )]
    NotRecorded { link: String, detail: String },
}

impl CliError {
    /// A bad-input refusal, with what was being read and why it could not be.
    pub fn bad_input(what: impl Into<String>, detail: impl fmt::Display) -> Self {
        CliError::BadInput {
            what: what.into(),
            detail: detail.to_string(),
        }
    }

    /// Add what the document could have said, for a refusal over a JSON document.
    ///
    /// serde names a closed set's values when the value is an unknown string, but not
    /// when it is the wrong type, and not when the field is missing. The command line
    /// has to name them in every case, so it appends them itself rather than relying on
    /// which shape the mistake took.
    pub fn naming(self, values: impl fmt::Display) -> Self {
        match self {
            CliError::BadInput { what, detail } => CliError::BadInput {
                what,
                detail: format!("{detail} ({values})"),
            },
            other => other,
        }
    }

    /// A short, stable name for this failure, for a caller that branches on the reason.
    pub fn code(&self) -> &'static str {
        match self {
            CliError::Store(error) => error.code(),
            CliError::Held(_) => "held",
            CliError::Harvest(error) => error.code(),
            CliError::BadInput { .. } => "bad_input",
            CliError::Json(_) => "cannot_serialise",
            CliError::Assets { .. } => "pr_assets_failed",
            CliError::PicturesLeft { .. } => "pictures_left",
            CliError::TooLate => "post_too_late",
            CliError::HeadUnknown => "head_unknown",
            CliError::ApprovedAnew => "approved_anew",
            CliError::WhoseUnknown { .. } => "whose_unknown",
            CliError::NotSignedOff => "not_signed_off",
            CliError::NotOwnAnyMore => "not_own_any_more",
            CliError::ChangedMeanwhile { .. } => "posted_after_draft_changed",
            CliError::ApprovalEnded { .. } => "posted_after_approval_ended",
            CliError::NotRecorded { .. } => "posted_not_recorded",
        }
    }

    /// True when the request was understood and refused, rather than Review Desk being
    /// unable to run. Refused is exit 1, broken is exit 2.
    pub fn is_refusal(&self) -> bool {
        match self {
            CliError::Store(error) => error.is_refusal(),
            CliError::Harvest(error) => error.is_refusal(),
            CliError::BadInput { .. }
            | CliError::Held(_)
            | CliError::WhoseUnknown { .. }
            | CliError::NotOwnAnyMore
            | CliError::NotSignedOff => true,
            CliError::Json(_)
            | CliError::ChangedMeanwhile { .. }
            | CliError::Assets { .. }
            | CliError::PicturesLeft { .. }
            | CliError::TooLate
            | CliError::HeadUnknown
            | CliError::ApprovedAnew
            | CliError::ApprovalEnded { .. }
            | CliError::NotRecorded { .. } => false,
        }
    }

    /// See [`StoreError::is_wrong_place`].
    pub fn is_wrong_place(&self) -> bool {
        matches!(self, CliError::Store(error) if error.is_wrong_place())
    }

    /// This failure as the one JSON document `--json` promises, on any exit code.
    pub fn document(&self) -> Value {
        let mut document = error_document(self.code(), &self.to_string(), self.is_refusal());
        // Who has it, in the fields the caller reads when it does get a review.
        if let CliError::Held(held) = self {
            document["outcome"] = json!(held.outcome);
            document["taken"] = json!(held.taken);
            document["review"] = json!(held.review);
        }
        document
    }
}

/// What happened to a self-review while it was being sent.
fn how_it_changed(by_a_commit: &bool) -> &'static str {
    if *by_a_commit {
        "The pull request got a new commit"
    } else {
        "Its draft was changed or sent back"
    }
}

/// How an approval ended while its review was being sent.
fn how_it_ended(by_a_commit: &bool) -> &'static str {
    if *by_a_commit {
        "A new commit took the approval off"
    } else {
        "The approval was taken back"
    }
}

/// The shape every failure takes with `--json`: a machine-readable code, a message for
/// a person, and which of the two exit codes it is, so a caller reading only standard
/// output still knows.
pub fn error_document(code: &str, message: &str, refused: bool) -> Value {
    json!({
        "error": {
            "code": code,
            "message": message,
            "kind": if refused { "refused" } else { "broken" },
        }
    })
}
