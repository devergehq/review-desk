//! The one error shape, and which HTTP status each code is.
//!
//! The contract has a single `Error` object with a machine-readable `code`, and says a
//! caller branches on the code and never on the message. So the code is what this type
//! carries and the status is derived from it, rather than the two being chosen
//! separately at each call site and drifting apart.
//!

use review_desk_harvest::HarvestError;
use review_desk_store::{Caller, StoreError};
use serde_json::{json, Value};

/// The contract's `ErrorCode`, and nothing outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    BadRequest,
    InvalidValue,
    NotFound,
    Conflict,
    /// The developer acted on a draft or a brief that has changed since it was shown to
    /// them. A `409` like `conflict`, and a code of its own because the page answers it
    /// differently: it reads the record again and shows the change — DEV-1346.
    ChangedSinceShown,
    /// A developer act without the developer's cookie — DEV-1346. See [`crate::developer`].
    NotTheDeveloper,
    /// A change sent to an address the page is not served at. See [`crate::guard`].
    WrongAddress,
    /// The page is open on another Mac, which may not do what the user signs for.
    NoSignOffRight,
    /// The Millryte app is updating, and asked for changes to wait.
    Updating,
    /// The body is larger than this server reads. Refused before anything is recorded.
    TooLarge,
    /// The records are on another Mac, or this server was started for another one.
    WrongMac,
    GithubUnavailable,
    StoreUnavailable,
}

impl Code {
    /// The wire string, exactly as the contract's enum spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::BadRequest => "bad_request",
            Code::InvalidValue => "invalid_value",
            Code::NotFound => "not_found",
            Code::Conflict => "conflict",
            Code::ChangedSinceShown => "changed_since_shown",
            Code::NotTheDeveloper => "not_the_developer",
            Code::WrongAddress => "wrong_address",
            Code::NoSignOffRight => "no_sign_off_right",
            Code::Updating => "updating",
            Code::TooLarge => "too_large",
            Code::WrongMac => "wrong_mac",
            Code::GithubUnavailable => "github_unavailable",
            Code::StoreUnavailable => "store_unavailable",
        }
    }

    /// The HTTP status this code is served as.
    ///
    /// Derived rather than passed in: `store_unavailable` must be tellable from a
    /// refusal without reading the message, and that guarantee is worth nothing if one
    /// handler can serve the same code as 500 and another as 400.
    pub fn status(self) -> u16 {
        match self {
            Code::BadRequest | Code::InvalidValue => 400,
            Code::NotTheDeveloper => 401,
            Code::WrongAddress | Code::NoSignOffRight => 403,
            Code::NotFound => 404,
            Code::Conflict | Code::ChangedSinceShown => 409,
            Code::TooLarge => 413,
            Code::StoreUnavailable => 500,
            Code::GithubUnavailable => 502,
            Code::Updating | Code::WrongMac => 503,
        }
    }
}

/// A refusal, or Review Desk being unable to run.
#[derive(Debug)]
pub struct ApiError {
    pub code: Code,
    pub message: String,
    /// The field at fault, when one value caused the refusal.
    pub field: Option<String>,
    /// What would have been accepted. The contract requires it on `invalid_value`: a
    /// caller that rejects input has to say what it would have taken.
    pub expected: Option<String>,
}

impl ApiError {
    fn new(code: Code, message: impl Into<String>) -> Self {
        ApiError {
            code,
            message: message.into(),
            field: None,
            expected: None,
        }
    }

    /// The request was understood and refused.
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(Code::BadRequest, message)
    }

    /// One value was not acceptable. `expected` is not optional here by convention:
    /// the contract says `invalid_value` names what it would have accepted.
    pub fn invalid_value(
        field: impl Into<String>,
        message: impl Into<String>,
        expected: impl Into<String>,
    ) -> Self {
        ApiError {
            field: Some(field.into()),
            expected: Some(expected.into()),
            ..Self::new(Code::InvalidValue, message)
        }
    }

    /// No such review, finding, draft or rule.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(Code::NotFound, message)
    }

    /// The record is not in a state the request can be performed against.
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(Code::Conflict, message)
    }

    /// A developer act, made without the developer's cookie.
    pub fn not_the_developer(message: impl Into<String>) -> Self {
        Self::new(Code::NotTheDeveloper, message)
    }

    /// A change sent to an address the page is not served at.
    pub fn wrong_address(message: impl Into<String>) -> Self {
        Self::new(Code::WrongAddress, message)
    }

    /// An act the user signs for, from a Mac that may not.
    pub fn no_sign_off_right(caller: &Caller) -> Self {
        let mac = caller.mac.as_ref().map_or("this Mac", |mac| &mac.name);
        Self::new(
            Code::NoSignOffRight,
            format!(
                "{mac} may not sign off. You can allow that in Millryte on the Mac with the \
                 records."
            ),
        )
    }

    /// A body over the limit. The four megabytes are `MAX_BODY`.
    pub fn too_large() -> Self {
        Self::new(
            Code::TooLarge,
            "This is too large: at most 4 MB. Nothing was recorded.",
        )
    }

    /// A change sent while the app is updating. Nothing was recorded.
    pub fn updating() -> Self {
        Self::new(Code::Updating, "updating, try again in a moment")
    }

    /// This server may not answer from its store on this Mac. Nothing was recorded.
    pub fn wrong_mac(message: impl Into<String>) -> Self {
        Self::new(Code::WrongMac, message)
    }

    /// Review Desk could not run.
    pub fn store_unavailable(message: impl Into<String>) -> Self {
        Self::new(Code::StoreUnavailable, message)
    }

    /// A read of GitHub that Review Desk needed could not be made. The developer's
    /// environment, not their request.
    pub fn github_unavailable(message: impl Into<String>) -> Self {
        Self::new(Code::GithubUnavailable, message)
    }

    /// Name the field at fault.
    pub fn about(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    /// The contract's `Error` object.
    pub fn document(&self) -> Value {
        let mut error = json!({ "code": self.code.as_str(), "message": self.message });
        // `field` and `expected` are `[string, 'null']` in the contract, so a null is a
        // valid answer, but writing them only when they say something keeps the body to
        // what is actually known.
        if let Some(field) = &self.field {
            error["field"] = json!(field);
        }
        if let Some(expected) = &self.expected {
            error["expected"] = json!(expected);
        }
        error
    }

    /// The HTTP status to serve this as.
    pub fn status(&self) -> u16 {
        self.code.status()
    }
}

/// The store's failures, mapped to the contract's codes.
///
/// The split is the store's own `is_refusal`, not a second opinion about it: the command
/// line already turns that boolean into exit 1 or exit 2, and the contract says
/// `store_unavailable` is the HTTP equivalent of exit 2. Reproducing the judgement here
/// would let the two surfaces disagree about the same failure.
impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        let message = error.to_string();
        match &error {
            StoreError::NotFound { .. } | StoreError::UnknownParent { .. } => {
                ApiError::not_found(message)
            }
            // Every one of these is a statement about the record rather than about the
            // request: the row is already there, the draft is not in a state this act can
            // be performed from, or the review holds work a delete would lose. The
            // contract declares 409 for all of them, and the store's own `is_refusal`
            // cannot make the distinction — it lumps state conflicts in with bad input,
            // because exit 1 covers both.
            StoreError::DuplicateReview { .. }
            | StoreError::DuplicateGithubComment { .. }
            | StoreError::DraftStatus { .. }
            | StoreError::DraftEdited { .. }
            | StoreError::NoDraftSection { .. }
            | StoreError::AlreadyDismissed { .. }
            | StoreError::SuggestionAnswered { .. }
            | StoreError::DismissedReview { .. }
            | StoreError::FinishedReview { .. }
            | StoreError::SupersededRound { .. }
            | StoreError::OlderOnGithub { .. }
            | StoreError::SelfReviewStopped { .. }
            | StoreError::NotDismissed { .. }
            | StoreError::ReviewStarted { .. }
            | StoreError::ReviewTaken { .. } => ApiError::conflict(message),
            StoreError::ShownMoved { .. } => ApiError::new(Code::ChangedSinceShown, message),
            StoreError::InvalidValue {
                field, expected, ..
            } => ApiError::invalid_value(*field, message, expected.clone()),
            _ if !error.is_refusal() => ApiError::new(Code::StoreUnavailable, message),
            _ => ApiError::bad_request(message),
        }
    }
}

/// The harvester's failures, mapped to the contract's codes.
///
/// Everything GitHub-shaped is `github_unavailable`: an absent `gh`, a logged-out `gh`,
/// a pull request that is not there. None of those is a refusal of the request, and the
/// contract keeps the code separate from `store_unavailable` precisely so the screen can
/// say which of the two it was.
impl From<HarvestError> for ApiError {
    fn from(error: HarvestError) -> Self {
        match error {
            HarvestError::Store(error) => error.into(),
            other => ApiError::github_unavailable(other.to_string()),
        }
    }
}
