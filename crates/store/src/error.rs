//! The store's error type.
//!
//! Callers must be able to tell a refused request from a broken Review Desk without
//! reading message text, so constraint failures get their own variants rather than
//! arriving as an opaque SQLite error.

use std::path::PathBuf;

use crate::caller::CALLER_ENV_VAR;

/// Everything the store can fail with.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// A review already exists for this repository, pull request and round.
    #[error("review already exists for {repo}#{pr} round {round}")]
    DuplicateReview { repo: String, pr: i64, round: i64 },

    /// A GitHub review comment is already linked to a different finding.
    #[error("GitHub comment {comment_id} is already linked to finding {review_id}/{seq}")]
    DuplicateGithubComment {
        comment_id: String,
        review_id: i64,
        seq: i64,
    },

    /// A draft is not at a status the change asked for can be made from.
    ///
    /// Its own variant rather than an `InvalidValue`, because nothing the caller typed
    /// was invalid: the request was understood and the record is simply not in a state
    /// that allows it. A caller branching on `code` can tell the two apart.
    #[error("the draft of review {review_id} is {found}, and {wanted}")]
    DraftStatus {
        review_id: i64,
        found: crate::model::DraftStatus,
        wanted: &'static str,
    },

    /// A session tried to change a finding the developer has decided on — DEV-1755.
    #[error(
        "the developer has decided on F{seq} of review {review_id} ({decision}), so a session \
         cannot {act}. Ask them in a message on the review if it should change"
    )]
    DeveloperDecided {
        review_id: i64,
        seq: i64,
        decision: String,
        act: &'static str,
    },

    /// A session said that the developer decided, or recorded what only the developer decides.
    #[error(
        "Only the developer records a decision, on the review's page in the dashboard. Nothing \
         was recorded. {way_on}"
    )]
    DeveloperOnly { way_on: &'static str },

    /// A session wrote the draft again without what the developer changed in it by hand.
    ///
    /// It always says what to read and what to do, because a session that only hears "no" tries
    /// the same thing again.
    #[error("{}", draft_edited(*review_id, *version, problem.as_deref(), true))]
    DraftEdited {
        review_id: i64,
        version: i64,
        /// What of theirs is missing, or `None` after they sent the draft back: then their words
        /// may change, and the session only has to have read them.
        problem: Option<String>,
    },

    /// A decision was made about a finding the draft is not composed of.
    ///
    /// Its own variant, because it is the one refusal a screen has something to say about:
    /// the draft was written as one block of markdown, so there is no paragraph of it that
    /// is F6's and nothing can cut one without guessing which characters to remove. A
    /// session that writes the draft in parts gets the buttons. Every draft written before
    /// migration 9 is in this state.
    #[error(
        "the draft of review {review_id} has no block for F{seq}, so there is nothing to \
         decide about: it was written as one block of markdown rather than in parts"
    )]
    NoDraftSection { review_id: i64, seq: i64 },

    /// A review is already dismissed, so a second dismissal would overwrite the time and
    /// the words of the one the developer actually made.
    ///
    /// **No time in the message.** The store holds times as integers and the server
    /// converts them at its own boundary, so a timestamp here would reach the developer
    /// as `1791780818`. When it was dismissed is on the review, which is what the page
    /// re-reads.
    #[error(
        "review {review_id} is already dismissed; restore it first to dismiss it again \
         with different words"
    )]
    AlreadyDismissed { review_id: i64 },

    /// A suggestion the developer has already answered — DEV-1334.
    ///
    /// An accepted suggestion is a decision in the record and is not taken twice; a
    /// dismissed one is not accepted afterwards, and an accepted one is not dismissed. Only
    /// a dismissal's reason may be said again.
    #[error(
        "the suggestion {which} of message {message} on review {review_id} is already {answered}"
    )]
    SuggestionAnswered {
        review_id: i64,
        message: i64,
        /// `1`, `2`, `3`, or "behind the whole answer" for *Turn into a finding*.
        which: String,
        answered: &'static str,
    },

    /// An act that needs an agent afterwards was asked for on a dismissed review.
    #[error(
        "review {review_id} is dismissed, so no session will be started for it and \
         nothing would come of {act}; bring it back first"
    )]
    DismissedReview { review_id: i64, act: &'static str },

    /// An act that needs an agent afterwards was asked for on a review whose pull request
    /// has merged or closed.
    ///
    /// **Its own variant rather than a reworded dismissal**, because the two are different
    /// facts and DEV-957 asks for them to be told apart everywhere: nobody dismissed this
    /// review, and there is nothing to bring back. `how` is the word GitHub used, so the
    /// message reads "merged" or "closed" rather than a term of Review Desk's own.
    #[error(
        "the pull request of review {review_id} {how}, so nothing would come of {act}: no \
         round of a {how} pull request can be posted"
    )]
    FinishedReview {
        review_id: i64,
        how: &'static str,
        act: &'static str,
    },

    /// An act that needs an agent afterwards was asked for on an unposted round a newer
    /// round has superseded.
    #[error(
        "review {review_id} is round {round}, and round {by_round} of the same pull \
         request is newer, so nothing would come of {act}: this round was never posted \
         and the newest round is the one that can be"
    )]
    SupersededRound {
        review_id: i64,
        round: i64,
        by_round: i64,
        act: &'static str,
    },

    /// This round's review went to GitHub before its approval ended, so nothing more of it can
    /// be posted (DEV-2072).
    #[error(
        "review {review_id} is on GitHub as review {github_review_id}, sent before its approval \
         ended, or its draft or commit changed, so nothing would come of {act}. Edit the review \
         on GitHub, or wait for another commit, which starts a new round"
    )]
    OlderOnGithub {
        review_id: i64,
        github_review_id: String,
        act: &'static str,
    },

    /// A review of the user's own pull request is not fit to go out without a sign-off
    /// (DEV-2124). `why` says what the session can repair.
    #[error("review {review_id} is a self-review and cannot go out without a sign-off: {why}")]
    SelfReviewStopped { review_id: i64, why: String },

    /// A review that is not dismissed cannot be brought back.
    #[error("review {review_id} is not dismissed, so there is nothing to bring back")]
    NotDismissed { review_id: i64 },

    /// A review holds work a delete would lose.
    ///
    /// **`lost` is "that" or "them", and it is a field rather than a word in the
    /// sentence.** "review 7 holds 2 findings, and deleting it would lose that" is what
    /// the one-word version said, and this message is not only read by the page: the page
    /// hides the button, so the refusal is what a developer sees on the race the hidden
    /// button cannot cover — a finding added between the page's read and the `DELETE`.
    /// `contract/README.md` says the API refuses in the same words the card uses, and
    /// [`ReviewWork::in_words`] is beside the thing that decides this one so the two
    /// cannot drift.
    #[error(
        "review {review_id} holds {holds}, and deleting it would lose {lost}: dismiss it \
         instead, which takes it out of the queue and keeps the record"
    )]
    ReviewStarted {
        review_id: i64,
        holds: String,
        lost: &'static str,
    },

    /// The calling Mac and session were handed over in a form that cannot be read.
    #[error("nothing was done: who is calling could not be read from {CALLER_ENV_VAR}: {why}")]
    UnknownCaller { why: String },

    /// The records are on another Mac, so no store is opened on this one.
    #[error(
        "nothing was done: this Mac is joined to {records_on}, which has the records, so no \
         store is opened here. Run `review-desk` as it is on your PATH, or open a new session, \
         and Millryte passes the call on"
    )]
    JoinedMac { records_on: String },

    /// It is not known whether this Mac has the records.
    #[error(
        "nothing was done: ~/.millryte/mac.json could not be read, so it is not known whether \
         this Mac has the records: {why}. Tell the developer"
    )]
    UnknownRole { why: String },

    /// A review was to be taken by a caller that names no session.
    #[error(
        "nothing was taken: a review is taken by an agent, and this call names no workspace \
         and no session. Outside Allele, give the session with --session"
    )]
    NoSession,

    /// A dispatcher on another Mac has the review, so this one cannot release it.
    #[error(
        "review {review_id} was taken on {mac_name}. Only that Mac can release it, or the \
         developer on the review's page"
    )]
    TakenElsewhere { review_id: i64, mac_name: String },

    /// The review is taken, so its row cannot be removed: that would free it unseen.
    #[error("review {review_id} is taken on {mac_name}; release it first")]
    ReviewTaken { review_id: i64, mac_name: String },

    /// The commit a dispatcher wants to take is one the pull request has moved on from.
    #[error(
        "nothing was taken: {head} is an older commit of {repo}#{pr}, which is at round \
         {round}, commit {head_now}. Read the pull request again. If it was pushed back to \
         {head}, run `review open` with that commit first"
    )]
    OldHead {
        repo: String,
        pr: i64,
        head: String,
        round: i64,
        head_now: String,
    },

    /// The review was posted, so there is nothing to start on this commit.
    #[error("nothing was taken: review {review_id} is posted already, and has no newer commit")]
    AlreadyPosted { review_id: i64 },

    /// A row was requested, or referenced, that is not there.
    /// The developer acted on something that has changed since it was shown to them.
    ///
    /// DEV-1346. Nothing was written: the act was about what the page showed, and that is
    /// no longer what the record holds. The page reads the draft again and shows the change.
    #[error(
        "the {what} of review {review_id} changed while you were reading it: {moved}. \
         Nothing was written; read it again and review the change"
    )]
    ShownMoved {
        what: &'static str,
        review_id: i64,
        moved: String,
    },

    /// A post of this review is already in flight — DEV-1347.
    ///
    /// `review-desk post` records the attempt before it calls GitHub, and a `pending` row is
    /// the one state that cannot say whether the review went up: the call may have been made
    /// and its answer lost. Posting again could put the same review up twice under the
    /// developer's name, so it is refused until the attempt is known to have failed.
    #[error(
        "review {review_id} already has a post in flight (attempt {tag_id}, recorded at \
         {since}), and it may have reached GitHub. Nothing was posted. Look for the review on \
         the pull request before trying again"
    )]
    PostInFlight {
        review_id: i64,
        tag_id: i64,
        since: i64,
    },

    /// A thread's line was measured on a commit that is not the one being posted — DEV-1347.
    ///
    /// `review-desk post` pins every comment to the reviewed head. A line counted on an
    /// earlier commit would land on whatever that number is now, silently, so the post is
    /// refused until the session re-reads the diff and records the line again.
    #[error(
        "F{finding_seq}'s line in review {review_id} was measured on {line_sha}, and the \
         review is posted at {head_sha}, so its comment could land on the wrong line. Nothing \
         was posted. Re-read the diff and record the finding's line on the head"
    )]
    ThreadOffHead {
        review_id: i64,
        finding_seq: i64,
        line_sha: String,
        head_sha: String,
    },

    /// The operating system's randomness could not be read, so no salt could be made.
    #[error("cannot read randomness from the operating system: {0}")]
    NoRandomness(#[source] std::io::Error),

    #[error("no {entity} with id {id}")]
    NotFound { entity: &'static str, id: String },

    /// A row referenced a parent row that does not exist.
    #[error("{entity} refers to {parent} {id}, which does not exist")]
    UnknownParent {
        entity: &'static str,
        parent: &'static str,
        id: String,
    },

    /// A session's reply does not follow the answer contract (`docs/answer-contract.md`).
    ///
    /// Its own variant, because the field is a path into the body (`suggests[1].to`) rather
    /// than one of the store's own names, and because the session is told to resend: the
    /// rule is the whole message, and nothing of the reply was kept.
    #[error("the reply does not follow the answer contract, so nothing was kept: {field}: {rule}")]
    NotTheContract { field: String, rule: String },

    /// An evidence run does not follow `evidence-run/v1` -- DEV-1549.
    ///
    /// `at` is a JSON path into the document, so the run's author can go to the line.
    #[error("the evidence does not follow evidence-run/v1, so nothing was recorded: {at}: {rule}")]
    NotTheEvidenceContract { at: String, rule: String },

    /// An evidence run still holds a credential. Review Desk serves the document over HTTP,
    /// so this is the last gate before one is.
    ///
    /// **The value is never in the message**: this is printed to a terminal and a log.
    #[error(
        "the evidence holds a secret, so nothing was recorded: {what} at {at}. Redact it with \
         evidence_lint.py --redact, and check the capture that wrote it"
    )]
    SecretInEvidence { at: String, what: String },

    /// An evidence run was made on a commit that is not the round's head.
    #[error(
        "this evidence was run at {found}, and round {round} (review {review_id}) is at \
         {head_sha}, so nothing was recorded: evidence from another commit does not describe \
         this one"
    )]
    EvidenceOffHead {
        review_id: i64,
        round: i64,
        found: String,
        head_sha: String,
    },

    /// An older run was put after a newer one.
    #[error(
        "this is evidence run {found}, and review {review_id} already holds run {newest}, so \
         nothing was recorded. A fresh evidence directory starts again at run 1: continue the \
         one that holds run {newest} with rerun.py instead"
    )]
    OlderEvidenceRun {
        review_id: i64,
        found: i64,
        newest: i64,
    },

    /// The same run was recorded before, and its copy has files that are not in the given folder
    /// any more. Replacing it could delete the only ones left.
    #[error(
        "run {run_n} of review {review_id} stays as it was, with its files. Some of them are not in \
         {dir} any more, and its copy may be the only one: {files}. To record it again, put them \
         back there first. The address of a page can only be added while they are there, so \
         publish the page before you clean up"
    )]
    EvidenceOnlyInCopy {
        review_id: i64,
        run_n: i64,
        dir: String,
        files: String,
    },

    /// An evidence file could not be copied beside the store, for a reason other than that it is
    /// not there. The run is as it was before.
    #[error("cannot keep a copy of the evidence file {path}: {source}")]
    EvidenceNotKept {
        path: String,
        #[source]
        source: std::io::Error,
    },

    /// The list in a folder of copied evidence files cannot be read, so nothing is known about
    /// them.
    #[error("cannot read the list of copied evidence files at {path}: {source}")]
    EvidenceListUnreadable {
        path: String,
        #[source]
        source: std::io::Error,
    },

    /// A value read from the database is not one this version of the code knows.
    #[error("{field} holds {value:?}, which is not a valid {field}; expected one of: {expected}")]
    InvalidValue {
        field: &'static str,
        value: String,
        expected: String,
    },

    /// The database could not be opened, or its directory could not be created.
    #[error("cannot open database at {path}: {source}")]
    Open {
        path: PathBuf,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },

    /// A migration failed to apply.
    #[error("migration {version} ({name}) failed: {source}")]
    Migration {
        version: i64,
        name: &'static str,
        #[source]
        source: rusqlite::Error,
    },

    /// The database is newer than this binary understands.
    #[error(
        "this store is version {found}, and Review Desk {version} reads up to {known}. \
         Nothing was changed. Update Review Desk.",
        version = env!("CARGO_PKG_VERSION")
    )]
    FromTheFuture { found: i64, known: i64 },

    /// The database ran steps of a build that was never released, under numbers that other
    /// steps have now.
    #[error(
        "this store was made by a test build of Review Desk, whose step {found} is not the one \
         that was released. Nothing was changed. Use another store, or put back a copy from \
         before the test build."
    )]
    OfATestBuild { found: i64 },

    /// Something a trial or development copy must not do — see [`crate::safe_mode`].
    #[error("safe mode: {why}")]
    SafeMode { why: String },

    /// No home directory could be determined, so the default path is unknowable.
    #[error("cannot determine the home directory; set REVIEW_DESK_DB to choose a database")]
    NoHome,

    /// Anything else SQLite reports.
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// The store's result alias.
pub type Result<T> = std::result::Result<T, StoreError>;

/// What a session is told when it writes over the developer's edit of a draft.
///
/// `shell` is whether to name the command too. A session that called a tool may have no shell.
fn draft_edited(review_id: i64, version: i64, problem: Option<&str>, shell: bool) -> String {
    let show = format!("review-desk draft show --review {review_id}");
    let (text, both) = if shell {
        (
            format!("`{show} --version {version}`, or "),
            format!(
                ": `{show} --version {version}` for the text and `{show}` for the note, or the \
                 `draft` part of review_read for both"
            ),
        )
    } else {
        (
            String::new(),
            ", both in the `draft` part of review_read".to_string(),
        )
    };
    match problem {
        Some(problem) => format!(
            "the developer edited the draft of review {review_id}, and version {version} is their \
             text. {problem}. To read it: {text}the `draft` part of review_read. Then \
             write the draft again, naming version {version} as the edit it follows. If a change of theirs cannot stay, leave the draft as it is and ask them in \
             a message on the review"
        ),
        None => format!(
            "the developer edited the draft of review {review_id} before they sent it back, and \
             version {version} is their text. Read that version and their note first{both}. \
             Then change the draft as the note asks, naming version {version} as the edit it follows. \
             Their words may change now, except in a finding they rewrote on the page"
        ),
    }
}

/// How the command line gives a review its ticket. [`StoreError::for_a_tool`] finds it by this.
pub(crate) const GIVE_THE_TICKET: &str = "Give it with `review open --ticket`";

impl StoreError {
    /// What a session is told that called a tool: the same, without what only a shell can use.
    pub fn for_a_tool(&self) -> String {
        match self {
            StoreError::DraftEdited {
                review_id,
                version,
                problem,
            } => draft_edited(*review_id, *version, problem.as_deref(), false),
            // `--to` names the message that a reply answers. The tool calls it `message`.
            StoreError::NotTheContract { field, rule } => StoreError::NotTheContract {
                field: field.clone(),
                rule: rule.replace("(--to)", "(`message`)"),
            }
            .to_string(),
            // No tool sets how a repository files its screenshots, so that is for the user.
            StoreError::InvalidValue {
                field,
                value,
                expected,
            } => match expected.split_once(GIVE_THE_TICKET) {
                Some((why, _)) => StoreError::InvalidValue {
                    field,
                    value: value.clone(),
                    expected: format!(
                        "{why}Give it with `review_open` and `ticket`, on the same head. Or ask \
                         the user whether this repository should file its screenshots by pull \
                         request"
                    ),
                }
                .to_string(),
                None => self.to_string(),
            },
            _ => self.to_string(),
        }
    }

    /// A short, stable name for this failure, for a caller that must branch on the
    /// reason rather than read the message.
    ///
    /// The exit code already says refused or broken; this says which refusal. It is
    /// part of the command line's JSON contract, so a new variant must be given a name
    /// here rather than falling through to a catch-all.
    pub fn code(&self) -> &'static str {
        match self {
            StoreError::DuplicateReview { .. } => "duplicate_review",
            StoreError::DuplicateGithubComment { .. } => "duplicate_github_comment",
            StoreError::DraftStatus { .. } => "draft_status",
            StoreError::DeveloperDecided { .. } => "developer_decided",
            StoreError::DeveloperOnly { .. } => "developer_only",
            StoreError::DraftEdited { .. } => "draft_edited",
            StoreError::NoDraftSection { .. } => "no_draft_section",
            StoreError::AlreadyDismissed { .. } => "already_dismissed",
            StoreError::SuggestionAnswered { .. } => "suggestion_answered",
            StoreError::DismissedReview { .. } => "dismissed_review",
            StoreError::FinishedReview { .. } => "finished_review",
            StoreError::SupersededRound { .. } => "superseded_round",
            StoreError::OlderOnGithub { .. } => "older_on_github",
            StoreError::SelfReviewStopped { .. } => "self_review_stopped",
            StoreError::NotDismissed { .. } => "not_dismissed",
            StoreError::ReviewStarted { .. } => "review_started",
            StoreError::UnknownCaller { .. } => "unknown_caller",
            StoreError::JoinedMac { .. } => "joined_mac",
            StoreError::UnknownRole { .. } => "unknown_role",
            StoreError::NoSession => "no_session",
            StoreError::TakenElsewhere { .. } => "taken_elsewhere",
            StoreError::ReviewTaken { .. } => "review_taken",
            StoreError::OldHead { .. } => "old_head",
            StoreError::AlreadyPosted { .. } => "already_posted",
            StoreError::ShownMoved { .. } => "changed_since_shown",
            StoreError::PostInFlight { .. } => "post_in_flight",
            StoreError::NoRandomness(_) => "no_randomness",
            StoreError::ThreadOffHead { .. } => "thread_off_head",
            StoreError::NotFound { .. } => "not_found",
            StoreError::UnknownParent { .. } => "unknown_parent",
            StoreError::InvalidValue { .. } => "invalid_value",
            StoreError::NotTheContract { .. } => "not_the_contract",
            StoreError::NotTheEvidenceContract { .. } => "not_the_evidence_contract",
            StoreError::SecretInEvidence { .. } => "secret_in_evidence",
            StoreError::EvidenceOffHead { .. } => "evidence_off_head",
            StoreError::OlderEvidenceRun { .. } => "older_evidence_run",
            StoreError::EvidenceOnlyInCopy { .. } => "evidence_only_in_copy",
            StoreError::EvidenceNotKept { .. } => "evidence_not_kept",
            StoreError::EvidenceListUnreadable { .. } => "evidence_list_unreadable",
            StoreError::Open { .. } => "cannot_open_database",
            StoreError::Migration { .. } => "migration_failed",
            StoreError::FromTheFuture { .. } => "database_from_the_future",
            StoreError::OfATestBuild { .. } => "database_of_a_test_build",
            StoreError::SafeMode { .. } => "safe_mode",
            StoreError::NoHome => "no_home",
            StoreError::Sqlite(_) => "database_error",
        }
    }

    /// True when a call may not go on because of who makes it or which Mac it is on. The
    /// agreement with the Millryte app gives these an exit code of their own.
    pub fn is_wrong_place(&self) -> bool {
        matches!(
            self,
            StoreError::UnknownCaller { .. }
                | StoreError::JoinedMac { .. }
                | StoreError::UnknownRole { .. }
        )
    }

    /// True when the request was understood and refused, rather than Review Desk
    /// itself being broken. DEV-851's exit codes rest on this split: refused is 1,
    /// broken is 2.
    pub fn is_refusal(&self) -> bool {
        matches!(
            self,
            StoreError::DuplicateReview { .. }
                | StoreError::DuplicateGithubComment { .. }
                | StoreError::DraftStatus { .. }
                | StoreError::DeveloperDecided { .. }
                | StoreError::DeveloperOnly { .. }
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
                | StoreError::UnknownCaller { .. }
                | StoreError::JoinedMac { .. }
                | StoreError::UnknownRole { .. }
                | StoreError::NoSession
                | StoreError::TakenElsewhere { .. }
                | StoreError::ReviewTaken { .. }
                | StoreError::OldHead { .. }
                | StoreError::AlreadyPosted { .. }
                | StoreError::ShownMoved { .. }
                | StoreError::PostInFlight { .. }
                | StoreError::ThreadOffHead { .. }
                | StoreError::NotFound { .. }
                | StoreError::UnknownParent { .. }
                | StoreError::InvalidValue { .. }
                | StoreError::NotTheContract { .. }
                | StoreError::NotTheEvidenceContract { .. }
                | StoreError::SecretInEvidence { .. }
                | StoreError::EvidenceOffHead { .. }
                | StoreError::OlderEvidenceRun { .. }
                | StoreError::EvidenceOnlyInCopy { .. }
                | StoreError::SafeMode { .. }
        )
    }
}
