//! The contract's forty-one operations, as a type.
//!
//! [`Operation::ALL`] is the point of this module: a test walks every operation the
//! contract declares and asserts that each one is routed and answers, rather than the set
//! of routes being whatever the handlers happened to grow. An operation added to
//! `openapi.yaml` and not to the server fails a test instead of 404ing in a browser.
//!
//! **That claim was false until DEV-930 and is now true.** `tests/operations.rs` asserted
//! `ALL.len() == 20` against a literal and read no file, so nothing anywhere tied these
//! variants to `openapi.yaml`'s `paths` — an operation could be added to the contract,
//! given an example, made producible from the store, and left unrouted, with every Rust
//! test green and the dashboard getting a 400. `the_contract_and_this_type_name_the_same_
//! operations` reads the contract's `operationId`s and asserts set equality with these.
//!
//! This file briefly carried a second job. DEV-861 was written while a sibling issue was
//! still changing the store, and thirteen operations could not be answered in full from
//! what `master` held; each named the store item it was waiting for and returned 501.
//! That sibling merged before this pull request opened, so every operation is answered
//! and the mechanism is gone rather than left behind returning `None` for everything.

/// One of the contract's operations, with its path parameters read out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    GetInbox,
    ListRepos,
    ListReviews,
    StartReview,
    ListDuplicateRounds,
    GetReview {
        review_id: i64,
    },
    DismissReview {
        review_id: i64,
    },
    RestoreReview {
        review_id: i64,
    },
    ReleaseReview {
        review_id: i64,
    },
    DeleteReview {
        review_id: i64,
    },
    FoldRound {
        review_id: i64,
    },
    ConfirmBrief {
        review_id: i64,
    },
    GetProblemStatement {
        review_id: i64,
    },
    GetReviewSession {
        review_id: i64,
    },
    GetWhosePullRequest {
        review_id: i64,
    },
    ListMessages {
        review_id: i64,
    },
    AskSession {
        review_id: i64,
    },
    RequestFreshSession {
        review_id: i64,
    },
    SetFindingDisposition {
        review_id: i64,
        seq: i64,
    },
    DecideFinding {
        review_id: i64,
        seq: i64,
    },
    AddFinding {
        review_id: i64,
    },
    DismissSuggestion {
        review_id: i64,
        seq: i64,
        suggestion: i64,
    },
    GetDraft {
        review_id: i64,
    },
    SaveDraft {
        review_id: i64,
    },
    ApproveDraft {
        review_id: i64,
    },
    SendBackDraft {
        review_id: i64,
    },
    GetDraftVersions {
        review_id: i64,
    },
    BringBackDraft {
        review_id: i64,
        version: i64,
    },
    RequestNitTicket {
        review_id: i64,
    },
    TicketRestAndApprove {
        review_id: i64,
    },
    ListReviewTimings,
    ListRules,
    PromoteRule {
        rule_id: i64,
    },
    DismissRule {
        rule_id: i64,
    },
    RetireRule {
        rule_id: i64,
    },
    DeferRule {
        rule_id: i64,
    },
    SignIn,
    /// `GET /developer`: whether the caller is signed in — DEV-1682.
    GetDeveloper,
    ListEvidenceRuns {
        review_id: i64,
    },
    GetEvidenceRun {
        review_id: i64,
        run: i64,
    },
    /// The file's path is not carried here, so this stays `Copy`: [`crate::api::Api`]
    /// reads it from the request path after `/files/`.
    GetEvidenceFile {
        review_id: i64,
        run: i64,
    },
}

impl Operation {
    /// Every operation, with placeholder parameters. For a test that walks the contract.
    pub const ALL: &'static [Operation] = &[
        Operation::GetInbox,
        Operation::ListRepos,
        Operation::ListReviews,
        Operation::StartReview,
        Operation::ListDuplicateRounds,
        Operation::GetReview { review_id: 1 },
        Operation::DismissReview { review_id: 1 },
        Operation::RestoreReview { review_id: 1 },
        Operation::ReleaseReview { review_id: 1 },
        Operation::DeleteReview { review_id: 1 },
        Operation::FoldRound { review_id: 1 },
        Operation::ConfirmBrief { review_id: 1 },
        Operation::GetProblemStatement { review_id: 1 },
        Operation::GetReviewSession { review_id: 1 },
        Operation::GetWhosePullRequest { review_id: 1 },
        Operation::ListMessages { review_id: 1 },
        Operation::AskSession { review_id: 1 },
        Operation::RequestFreshSession { review_id: 1 },
        Operation::SetFindingDisposition {
            review_id: 1,
            seq: 1,
        },
        Operation::DecideFinding {
            review_id: 1,
            seq: 1,
        },
        Operation::AddFinding { review_id: 1 },
        Operation::DismissSuggestion {
            review_id: 1,
            seq: 1,
            suggestion: 1,
        },
        Operation::GetDraft { review_id: 1 },
        Operation::SaveDraft { review_id: 1 },
        Operation::ApproveDraft { review_id: 1 },
        Operation::SendBackDraft { review_id: 1 },
        Operation::GetDraftVersions { review_id: 1 },
        Operation::BringBackDraft {
            review_id: 1,
            version: 1,
        },
        Operation::RequestNitTicket { review_id: 1 },
        Operation::TicketRestAndApprove { review_id: 1 },
        Operation::ListReviewTimings,
        Operation::ListRules,
        Operation::PromoteRule { rule_id: 1 },
        Operation::DismissRule { rule_id: 1 },
        Operation::RetireRule { rule_id: 1 },
        Operation::DeferRule { rule_id: 1 },
        Operation::SignIn,
        Operation::GetDeveloper,
        Operation::ListEvidenceRuns { review_id: 1 },
        Operation::GetEvidenceRun {
            review_id: 1,
            run: 1,
        },
        Operation::GetEvidenceFile {
            review_id: 1,
            run: 1,
        },
    ];

    /// The `operationId` from `contract/openapi.yaml`.
    pub fn id(self) -> &'static str {
        match self {
            Operation::GetInbox => "getInbox",
            Operation::ListRepos => "listRepos",
            Operation::ListReviews => "listReviews",
            Operation::StartReview => "startReview",
            Operation::ListDuplicateRounds => "listDuplicateRounds",
            Operation::GetReview { .. } => "getReview",
            Operation::DismissReview { .. } => "dismissReview",
            Operation::RestoreReview { .. } => "restoreReview",
            Operation::ReleaseReview { .. } => "releaseReview",
            Operation::DeleteReview { .. } => "deleteReview",
            Operation::FoldRound { .. } => "foldRound",
            Operation::ConfirmBrief { .. } => "confirmBrief",
            Operation::GetProblemStatement { .. } => "getProblemStatement",
            Operation::GetReviewSession { .. } => "getReviewSession",
            Operation::GetWhosePullRequest { .. } => "getWhosePullRequest",
            Operation::ListMessages { .. } => "listMessages",
            Operation::AskSession { .. } => "askSession",
            Operation::RequestFreshSession { .. } => "requestFreshSession",
            Operation::SetFindingDisposition { .. } => "setFindingDisposition",
            Operation::DecideFinding { .. } => "decideFinding",
            Operation::AddFinding { .. } => "addFinding",
            Operation::DismissSuggestion { .. } => "dismissSuggestion",
            Operation::GetDraft { .. } => "getDraft",
            Operation::SaveDraft { .. } => "saveDraft",
            Operation::ApproveDraft { .. } => "approveDraft",
            Operation::SendBackDraft { .. } => "sendBackDraft",
            Operation::GetDraftVersions { .. } => "getDraftVersions",
            Operation::BringBackDraft { .. } => "bringBackDraft",
            Operation::RequestNitTicket { .. } => "requestNitTicket",
            Operation::TicketRestAndApprove { .. } => "ticketRestAndApprove",
            Operation::ListReviewTimings => "listReviewTimings",
            Operation::ListRules => "listRules",
            Operation::PromoteRule { .. } => "promoteRule",
            Operation::DismissRule { .. } => "dismissRule",
            Operation::RetireRule { .. } => "retireRule",
            Operation::DeferRule { .. } => "deferRule",
            Operation::SignIn => "signIn",
            Operation::GetDeveloper => "getDeveloper",
            Operation::ListEvidenceRuns { .. } => "listEvidenceRuns",
            Operation::GetEvidenceRun { .. } => "getEvidenceRun",
            Operation::GetEvidenceFile { .. } => "getEvidenceFile",
        }
    }

    /// Whether this operation is one only the developer may make — DEV-1346, DEV-1643.
    ///
    /// **Every change, and a rule rather than a list**: whatever is not a read, except
    /// signing in, which is how the developer becomes one. An operation added later needs the
    /// cookie without anybody adding it here. `tests/developer.rs` checks that the contract
    /// marks the same ones with `security: developerCookie`, and sends each of them with no
    /// cookie and expects a `401`.
    ///
    /// The agent's verbs — `brief put`, `finding add`, `layer set` — are the command line's
    /// and never reach this server.
    pub fn is_developer_act(self) -> bool {
        !self.route().starts_with("GET ") && self != Operation::SignIn
    }

    /// Whether another Mac needs the right to sign off for this, besides the sign-in.
    ///
    /// **Every change does, except asking for something or telling somebody something**, which
    /// is what the agreement between two Macs leaves free. A new operation that changes
    /// something needs the right by itself, until it is named here on purpose.
    pub fn needs_sign_off_right(&self) -> bool {
        self.is_developer_act()
            && !matches!(
                self,
                Operation::StartReview
                    | Operation::AskSession { .. }
                    | Operation::RequestFreshSession { .. }
            )
    }

    /// Whether this operation is held to what the developer was shown — DEV-1346.
    ///
    /// The four sign-offs. Each takes back a hash the page was served and is refused with
    /// a `409` that writes nothing when the record has moved since. Every one of them is a
    /// developer act too; `tests/developer.rs` fails if one is not.
    pub fn binds_what_was_shown(self) -> bool {
        matches!(
            self,
            Operation::ConfirmBrief { .. }
                | Operation::ApproveDraft { .. }
                | Operation::TicketRestAndApprove { .. }
                | Operation::SendBackDraft { .. }
        )
    }

    /// The method and path this operation is reached at, for a test and for the 501's
    /// message.
    pub fn route(self) -> String {
        match self {
            Operation::GetInbox => "GET /inbox".to_string(),
            Operation::ListRepos => "GET /repos".to_string(),
            Operation::ListReviews => "GET /reviews".to_string(),
            Operation::StartReview => "POST /reviews".to_string(),
            Operation::ListDuplicateRounds => "GET /duplicate-rounds".to_string(),
            Operation::GetReview { review_id } => format!("GET /reviews/{review_id}"),
            Operation::DismissReview { review_id } => {
                format!("POST /reviews/{review_id}/dismiss")
            }
            Operation::RestoreReview { review_id } => {
                format!("POST /reviews/{review_id}/restore")
            }
            Operation::ReleaseReview { review_id } => {
                format!("POST /reviews/{review_id}/release")
            }
            Operation::DeleteReview { review_id } => format!("DELETE /reviews/{review_id}"),
            Operation::FoldRound { review_id } => {
                format!("POST /reviews/{review_id}/fold")
            }
            Operation::ConfirmBrief { review_id } => {
                format!("POST /reviews/{review_id}/brief/confirm")
            }
            Operation::GetProblemStatement { review_id } => {
                format!("GET /reviews/{review_id}/brief/problem-statement")
            }
            Operation::GetReviewSession { review_id } => {
                format!("GET /reviews/{review_id}/session")
            }
            Operation::GetWhosePullRequest { review_id } => {
                format!("GET /reviews/{review_id}/whose")
            }
            Operation::ListMessages { review_id } => format!("GET /reviews/{review_id}/messages"),
            Operation::AskSession { review_id } => format!("POST /reviews/{review_id}/messages"),
            Operation::RequestFreshSession { review_id } => {
                format!("POST /reviews/{review_id}/fresh-session")
            }
            Operation::SetFindingDisposition { review_id, seq } => {
                format!("PATCH /reviews/{review_id}/findings/{seq}")
            }
            Operation::DecideFinding { review_id, seq } => {
                format!("POST /reviews/{review_id}/findings/{seq}/decide")
            }
            Operation::AddFinding { review_id } => format!("POST /reviews/{review_id}/findings"),
            Operation::DismissSuggestion {
                review_id,
                seq,
                suggestion,
            } => {
                format!("POST /reviews/{review_id}/messages/{seq}/suggestions/{suggestion}/dismiss")
            }
            Operation::GetDraft { review_id } => format!("GET /reviews/{review_id}/draft"),
            Operation::SaveDraft { review_id } => format!("PUT /reviews/{review_id}/draft"),
            Operation::ApproveDraft { review_id } => {
                format!("POST /reviews/{review_id}/draft/approve")
            }
            Operation::SendBackDraft { review_id } => {
                format!("POST /reviews/{review_id}/draft/send-back")
            }
            Operation::GetDraftVersions { review_id } => {
                format!("GET /reviews/{review_id}/draft/versions")
            }
            Operation::BringBackDraft { review_id, version } => {
                format!("POST /reviews/{review_id}/draft/versions/{version}/bring-back")
            }
            Operation::RequestNitTicket { review_id } => {
                format!("POST /reviews/{review_id}/held-back/ticket")
            }
            Operation::TicketRestAndApprove { review_id } => {
                format!("POST /reviews/{review_id}/draft/ticket-and-approve")
            }
            Operation::ListReviewTimings => "GET /timings".to_string(),
            Operation::ListRules => "GET /rules".to_string(),
            Operation::PromoteRule { rule_id } => format!("POST /rules/{rule_id}/promote"),
            Operation::DismissRule { rule_id } => format!("POST /rules/{rule_id}/dismiss"),
            Operation::RetireRule { rule_id } => format!("POST /rules/{rule_id}/retire"),
            Operation::DeferRule { rule_id } => format!("POST /rules/{rule_id}/defer"),
            Operation::SignIn => "POST /developer/sign-in".to_string(),
            Operation::GetDeveloper => "GET /developer".to_string(),
            Operation::ListEvidenceRuns { review_id } => {
                format!("GET /reviews/{review_id}/evidence")
            }
            Operation::GetEvidenceRun { review_id, run } => {
                format!("GET /reviews/{review_id}/evidence/{run}")
            }
            Operation::GetEvidenceFile { review_id, run } => {
                format!("GET /reviews/{review_id}/evidence/{run}/files/{{path}}")
            }
        }
    }
}

/// What a request was asking for.
#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    /// One of the contract's operations.
    Operation(Operation),
    /// `GET /health`, which is not in the contract: it is the server saying it is up and
    /// its database is open, which a person starting it wants and no screen needs.
    Health,
    /// A path under the API prefix that no operation claims.
    Unknown,
    /// A method this path does have an operation for, but not with this method.
    WrongMethod,
}

/// Match a method and an API path — the part after `/api/v1` — to an operation.
pub fn match_route(method: &str, path: &str) -> Target {
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let number = |segment: &str| segment.parse::<i64>().ok().filter(|value| *value >= 1);

    // A path shape that exists is separated from one that does not, so "no such
    // endpoint" and "not with that verb" are different things to tell a client. Both are
    // refusals the contract has a code for — `not_found` and `bad_request` — and neither
    // is a 405: the contract declares no 405 and `ErrorCode` has no word for one, so
    // inventing a status would be a worse answer than a shape the client already parses.
    let (target, allowed) = match segments.as_slice() {
        ["health"] => (Target::Health, method == "GET"),
        ["inbox"] => (Target::Operation(Operation::GetInbox), method == "GET"),
        ["repos"] => (Target::Operation(Operation::ListRepos), method == "GET"),
        ["rules"] => (Target::Operation(Operation::ListRules), method == "GET"),
        // **Not under `/reviews`**, because it is about who is asking rather than about any
        // review. See `crate::developer`.
        ["developer"] => (Target::Operation(Operation::GetDeveloper), method == "GET"),
        ["developer", "sign-in"] => (Target::Operation(Operation::SignIn), method == "POST"),
        // **`/duplicate-rounds`, beside `/timings` and for its stated reason**: the review
        // paths take an integer id, so a word here would be a path shape of its own anyway.
        // It is the one-off tidy's read, and it is a read: the acts it proposes are
        // `POST /reviews/{id}/fold` and the dismissal that already exists.
        ["duplicate-rounds"] => (
            Target::Operation(Operation::ListDuplicateRounds),
            method == "GET",
        ),
        // **`/timings`, not `/reviews/timings`.** The review paths take an integer id, so
        // a sibling segment there would be read as a review called "timings" and come back
        // as `Unknown`.
        ["timings"] => (
            Target::Operation(Operation::ListReviewTimings),
            method == "GET",
        ),
        // **Two methods on one path**, the shape `/reviews/{id}/draft` below already has:
        // reading the list and starting a review are different operations at the same
        // address. The fall-through carries `StartReview` because `Target::WrongMethod`
        // discards the operation, so which of the two it names is immaterial — what
        // matters is that a third verb is a wrong verb and not an unknown path.
        ["reviews"] => match method {
            "GET" => (Target::Operation(Operation::ListReviews), true),
            "POST" => (Target::Operation(Operation::StartReview), true),
            _ => (Target::Operation(Operation::StartReview), false),
        },

        // **Two methods on one path**, as `/reviews` and `/reviews/{id}/draft` already
        // are: reading a review and deleting one are different operations at the same
        // address. `DELETE` is the verb for it rather than a `/delete` sub-path, because
        // the contract's other review paths are all acts the review goes on to have —
        // confirm, approve, send back — and this one is the review ceasing to exist.
        ["reviews", id] => match (number(id), method) {
            (Some(review_id), "GET") => {
                (Target::Operation(Operation::GetReview { review_id }), true)
            }
            (Some(review_id), "DELETE") => (
                Target::Operation(Operation::DeleteReview { review_id }),
                true,
            ),
            (Some(review_id), _) => (Target::Operation(Operation::GetReview { review_id }), false),
            (None, _) => (Target::Unknown, true),
        },
        ["reviews", id, "dismiss"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::DismissReview { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },
        // **A sub-path rather than a verb on `/reviews/{id}`**, which `DELETE` already has:
        // a fold is an act the round *has*, like a dismissal and a restore, and it is not
        // the same act as a delete — it records the folded round's head on the newest round
        // before the row goes.
        ["reviews", id, "fold"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::FoldRound { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "restore"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::RestoreReview { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "release"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::ReleaseReview { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "brief", "confirm"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::ConfirmBrief { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "brief", "problem-statement"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::GetProblemStatement { review_id }),
                method == "GET",
            ),
            None => (Target::Unknown, true),
        },
        // **A read of the review's session, beside the review rather than inside it.** The
        // answer comes from Allele, not the record, and is asked every five seconds while a
        // page is open; folding it into `GET /reviews/{id}` would make every read of the
        // review wait on another program.
        ["reviews", id, "session"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::GetReviewSession { review_id }),
                method == "GET",
            ),
            None => (Target::Unknown, true),
        },
        // Beside the review for the same reason: the answer is GitHub's, not the record's.
        ["reviews", id, "whose"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::GetWhosePullRequest { review_id }),
                method == "GET",
            ),
            None => (Target::Unknown, true),
        },
        // **Two methods on one path**, as `/reviews` is: reading the conversation and adding
        // to it. Only the developer's ask is a write here; a session replies through the
        // command line, and a send-back is still `POST …/draft/send-back`.
        ["reviews", id, "messages"] => match (number(id), method) {
            (Some(review_id), "GET") => (
                Target::Operation(Operation::ListMessages { review_id }),
                true,
            ),
            (Some(review_id), "POST") => {
                (Target::Operation(Operation::AskSession { review_id }), true)
            }
            (Some(review_id), _) => (
                Target::Operation(Operation::ListMessages { review_id }),
                false,
            ),
            (None, _) => (Target::Unknown, true),
        },
        ["reviews", id, "fresh-session"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::RequestFreshSession { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "findings"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::AddFinding { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "messages", seq, "suggestions", suggestion, "dismiss"] => {
            match (number(id), number(seq), number(suggestion)) {
                (Some(review_id), Some(seq), Some(suggestion)) => (
                    Target::Operation(Operation::DismissSuggestion {
                        review_id,
                        seq,
                        suggestion,
                    }),
                    method == "POST",
                ),
                _ => (Target::Unknown, true),
            }
        }
        ["reviews", id, "findings", seq] => match (number(id), number(seq)) {
            (Some(review_id), Some(seq)) => (
                Target::Operation(Operation::SetFindingDisposition { review_id, seq }),
                method == "PATCH",
            ),
            _ => (Target::Unknown, true),
        },
        ["reviews", id, "findings", seq, "decide"] => match (number(id), number(seq)) {
            (Some(review_id), Some(seq)) => (
                Target::Operation(Operation::DecideFinding { review_id, seq }),
                method == "POST",
            ),
            _ => (Target::Unknown, true),
        },
        ["reviews", id, "draft"] => match (number(id), method) {
            (Some(review_id), "GET") => {
                (Target::Operation(Operation::GetDraft { review_id }), true)
            }
            (Some(review_id), "PUT") => {
                (Target::Operation(Operation::SaveDraft { review_id }), true)
            }
            (Some(review_id), _) => (Target::Operation(Operation::GetDraft { review_id }), false),
            (None, _) => (Target::Unknown, true),
        },
        ["reviews", id, "draft", "approve"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::ApproveDraft { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "draft", "send-back"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::SendBackDraft { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "draft", "versions"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::GetDraftVersions { review_id }),
                method == "GET",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "draft", "versions", version, "bring-back"] => {
            match (number(id), number(version)) {
                (Some(review_id), Some(version)) => (
                    Target::Operation(Operation::BringBackDraft { review_id, version }),
                    method == "POST",
                ),
                _ => (Target::Unknown, true),
            }
        }
        ["reviews", id, "draft", "ticket-and-approve"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::TicketRestAndApprove { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "held-back", "ticket"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::RequestNitTicket { review_id }),
                method == "POST",
            ),
            None => (Target::Unknown, true),
        },

        // **The review's evidence runs (DEV-1550)**: reads, and the files they name.
        ["reviews", id, "evidence"] => match number(id) {
            Some(review_id) => (
                Target::Operation(Operation::ListEvidenceRuns { review_id }),
                method == "GET",
            ),
            None => (Target::Unknown, true),
        },
        ["reviews", id, "evidence", run] => match (number(id), number(run)) {
            (Some(review_id), Some(run)) => (
                Target::Operation(Operation::GetEvidenceRun { review_id, run }),
                method == "GET",
            ),
            _ => (Target::Unknown, true),
        },
        ["reviews", id, "evidence", run, "files", _, ..] => match (number(id), number(run)) {
            (Some(review_id), Some(run)) => (
                Target::Operation(Operation::GetEvidenceFile { review_id, run }),
                method == "GET",
            ),
            _ => (Target::Unknown, true),
        },

        ["rules", id, verb] => match (number(id), *verb) {
            (Some(rule_id), "promote") => (
                Target::Operation(Operation::PromoteRule { rule_id }),
                method == "POST",
            ),
            (Some(rule_id), "dismiss") => (
                Target::Operation(Operation::DismissRule { rule_id }),
                method == "POST",
            ),
            (Some(rule_id), "retire") => (
                Target::Operation(Operation::RetireRule { rule_id }),
                method == "POST",
            ),
            (Some(rule_id), "defer") => (
                Target::Operation(Operation::DeferRule { rule_id }),
                method == "POST",
            ),
            _ => (Target::Unknown, true),
        },

        _ => (Target::Unknown, true),
    };

    match (target, allowed) {
        (Target::Unknown, _) => Target::Unknown,
        (target, true) => target,
        (_, false) => Target::WrongMethod,
    }
}
