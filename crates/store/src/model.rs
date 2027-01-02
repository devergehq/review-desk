//! The five record entities and the closed sets of values they hold.
//!
//! Each closed set is a Rust enum stored as text. Every one can name its own valid
//! values, because a caller that rejects input has to say what it would have accepted.

use serde::{Deserialize, Serialize};

use crate::entities::brief_structure::{
    BlindPassState, BriefBlindPass, BriefDisagreement, BriefFlowRow, BriefOpenChoice,
    BriefOptionVerdict, BriefPart, BriefProblem, BriefSupportTable, OptionProposer,
};
use crate::error::StoreError;

/// Seconds since the Unix epoch. Review Desk stores times as integers and leaves
/// formatting to whatever displays them.
pub type Timestamp = i64;

/// The current time, in seconds since the Unix epoch.
pub fn now() -> Timestamp {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// Defines a closed set of values stored as text, with parsing, display, the full list
/// of valid values, and SQLite conversion.
///
/// A variant may carry its own documentation. That is not decoration: `WorkKind`'s four
/// values are a published interface, and what an agent is supposed to *do* about each one
/// belongs against the value rather than in a paragraph above the set.
///
/// Re-exported to the crate below, so a module that holds its own entity holds its own
/// closed sets too and still gets the one definition of what a closed set is.
macro_rules! string_enum {
    (
        $(#[$meta:meta])*
        $name:ident as $field:literal {
            $($(#[$variant_meta:meta])* $variant:ident => $text:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $($(#[$variant_meta])* #[serde(rename = $text)] $variant),+
        }

        impl $name {
            /// Every value, in declaration order.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// The stored text for this value.
            pub fn as_str(&self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }

            /// The valid values, comma separated, for an error message.
            pub fn valid_values() -> String {
                Self::ALL
                    .iter()
                    .map(|value| value.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl std::str::FromStr for $name {
            type Err = StoreError;

            // Fully qualified, because this macro is used from modules that import the
            // crate's own one-parameter `Result` alias, where a bare `Result<Self, _>`
            // resolves to that and fails to compile.
            fn from_str(text: &str) -> ::std::result::Result<Self, Self::Err> {
                match text {
                    $($text => Ok($name::$variant),)+
                    other => Err(StoreError::InvalidValue {
                        field: $field,
                        value: other.to_string(),
                        expected: Self::valid_values(),
                    }),
                }
            }
        }

        impl rusqlite::ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
                Ok(rusqlite::types::ToSqlOutput::from(self.as_str()))
            }
        }

        impl rusqlite::types::FromSql for $name {
            fn column_result(
                value: rusqlite::types::ValueRef<'_>,
            ) -> rusqlite::types::FromSqlResult<Self> {
                let text = value.as_str()?;
                text.parse::<$name>()
                    .map_err(|error| rusqlite::types::FromSqlError::Other(Box::new(error)))
            }
        }
    };
}

pub(crate) use string_enum;

string_enum! {
    /// How much a finding matters.
    Severity as "severity" {
        Blocker => "blocker",
        Should => "should",
        Nit => "nit",
        Question => "question",
    }
}

impl Severity {
    /// The word a finding's heading in the draft body is written with.
    ///
    /// **The one place this casing lives.** A draft's finding heading is composed, not
    /// stored — see [`crate::DraftSection`] — so "Blocker" appears in the posted review
    /// because of this function and nowhere else. The wire string stays lower case; a
    /// screen that wants its own casing derives it from that.
    pub fn label(self) -> &'static str {
        match self {
            Severity::Blocker => "Blocker",
            Severity::Should => "Should",
            Severity::Nit => "Nit",
            Severity::Question => "Question",
        }
    }

    /// The glyph the house style puts before that word in what posts.
    ///
    /// **The one place these four live, and they belong to the posted review rather than
    /// to a screen.** They are `house-style.md`'s own vocabulary table — 🔴 Blocker,
    /// 🟠 Should, ⚪ Nit, 🔵 Question — and the same file's "Casing and formatting" rule is
    /// that the *word* carries the severity. So a glyph is never on its own: the index row
    /// the posted body carries asks for both, and the pages grade a finding with
    /// `SeverityTag` and not with this.
    pub fn glyph(self) -> &'static str {
        match self {
            Severity::Blocker => "🔴",
            Severity::Should => "🟠",
            Severity::Nit => "⚪",
            Severity::Question => "🔵",
        }
    }

    /// Most serious first: blocker, should, question, nit.
    ///
    /// **Question sits above nit**, which is the order the dashboard already sorts by —
    /// `web/app/utils/findings.ts`'s `SEVERITY_ORDER` — and not the order this enum is
    /// declared in. A question is something the reviewer could not answer and the author
    /// can; a nit is something neither of them has to do anything about. The index of the
    /// posted body is in this order, so a reader meets the review's worst news first.
    pub fn rank(self) -> u8 {
        match self {
            Severity::Blocker => 0,
            Severity::Should => 1,
            Severity::Question => 2,
            Severity::Nit => 3,
        }
    }
}

string_enum! {
    /// What is to become of a finding in this round's draft.
    Disposition as "disposition" {
        InDraft => "in_draft",
        HeldBack => "held_back",
        Suppressed => "suppressed",
    }
}

string_enum! {
    /// What happened to a finding.
    ///
    /// The last three are what the harvester records. `Replied` is deliberately not
    /// `Accepted` or `Rejected`: deciding which a reply was needs judgement, and the
    /// harvester is deterministic. It stores the reply and leaves the reading of it to
    /// a person or an agent.
    OutcomeKind as "kind" {
        Cut => "cut",
        Regraded => "regraded",
        Rewritten => "rewritten",
        Kept => "kept",
        /// The finding was rejected, with a reason. Recorded by the developer when they
        /// accept the author's reason, which is what `RuleCounts::rejected_with_reason`
        /// counts — the reason is the outcome's detail, and an outcome with none is not
        /// counted.
        Rejected => "rejected",
        /// Moved to a ticket instead of being posted. Added by DEV-877, for the
        /// developer's "to a ticket" on a held-back nit, "move to a ticket" on a carried
        /// finding, and "ticket what is left" on the whole review.
        Ticketed => "ticketed",
        /// Withdrawn by the developer: the finding no longer stands. Distinct from `Cut`,
        /// which is a finding that stands and is not being posted this round.
        Withdrawn => "withdrawn",
        RaisedAgain => "raised_again",
        Replied => "replied",
        ThreadResolved => "thread_resolved",
        CodeChangedAfter => "code_changed_after",
        /// The harvester could not say whether the code a finding points at changed after
        /// the review was posted, and records why. DEV-1344. **Not an author's act and
        /// not a nought**: the commit the review read can be gone from GitHub after a
        /// force-push, and "unchanged" is a claim the record could not support. The
        /// reason is the detail's `reason`; the inbox never lists it as the author's.
        CodeChangeUnknown => "code_change_unknown",
    }
}

string_enum! {
    /// What a line of a stored hunk is: added by the pull request, removed by it, or
    /// carried through unchanged.
    ///
    /// Words rather than `+`, `-` and a space. The marker is a fact about the line; which
    /// character draws it is the page's business, and board A2 draws the removal as `−`,
    /// which is not the character a diff uses.
    HunkLineMarker as "marker" {
        Added => "added",
        Removed => "removed",
        Unchanged => "unchanged",
    }
}

string_enum! {
    /// Whether a finding's proof was reproduced or only read.
    ///
    /// **`Unknown` is the default and it is the honest one.** An agent that says nothing
    /// has not said the finding was read rather than run; it has said nothing. Boards A2
    /// and A3 badge `Reproduced` and show no badge otherwise, so a default of `read_not_run`
    /// would put a claim about the method on every finding written before this field
    /// existed.
    Verification as "verification" {
        Reproduced => "reproduced",
        ReadNotRun => "read_not_run",
        Unknown => "unknown",
    }
}

string_enum! {
    /// What a pull request was last seen to be.
    PrState as "pr_state" {
        Open => "open",
        Merged => "merged",
        Closed => "closed",
    }
}

impl PrState {
    /// Whether this pull request is finished with, and so has nothing left to harvest.
    pub fn is_settled(&self) -> bool {
        matches!(self, PrState::Merged | PrState::Closed)
    }
}

string_enum! {
    /// Why a pull request is out of play: in neither state a review can be worked on, and
    /// in neither state that is final.
    ///
    /// **Two values, and both of them undo themselves.** A pull request converted to draft
    /// is the author saying "not yet"; a withdrawn review request is somebody saying "not
    /// you". DEV-962: the review "leaves the queue and returns when it's ready or
    /// re-requested" — so this is not [`PrState::is_settled`]'s question and not a
    /// dismissal, which is the developer's own act on a review they decline.
    ///
    /// **Asserted by the caller watching GitHub, never read by Review Desk**, which polls
    /// nothing and writes nothing to GitHub. `review out-of-play` records it and
    /// `review in-play` clears it.
    OutOfPlay as "out_of_play" {
        /// The pull request was converted to a draft.
        Draft => "draft",
        /// The review request was withdrawn.
        Withdrawn => "withdrawn",
    }
}

string_enum! {
    /// Who brought an outcome about.
    Actor as "by" {
        Developer => "developer",
        Author => "author",
        Harvester => "harvester",
    }
}

string_enum! {
    /// What made a version of a draft.
    DraftWriter as "written_by" {
        /// A session wrote the draft.
        Session => "session",
        /// The developer, in the editor.
        Developer => "developer",
        /// The developer made an earlier version the draft again.
        BroughtBack => "brought_back",
        /// The developer decided about a finding, and the draft changed with it.
        Decision => "decision",
        /// A session changed a finding, and the draft with it.
        Finding => "finding",
    }
}

string_enum! {
    /// How far a rule has graduated.
    RuleStage as "stage" {
        Proposed => "proposed",
        Active => "active",
        Lint => "lint",
        Ci => "ci",
        Retired => "retired",
    }
}

string_enum! {
    /// Where a draft has got to.
    ///
    /// The transitions, and nothing else: `drafting → ready → approved → posted`, with
    /// `ready ⇄ sent_back`. Only the last one involves GitHub, and the review session
    /// makes it, not Review Desk.
    DraftStatus as "status" {
        Drafting => "drafting",
        Ready => "ready",
        Approved => "approved",
        SentBack => "sent_back",
        Posted => "posted",
    }
}

impl DraftStatus {
    /// Whether a draft at this status may still be rewritten.
    ///
    /// An approved draft is what the review session reads and posts, so editing it
    /// underneath would change what gets posted.
    pub fn is_writable(&self) -> bool {
        !matches!(self, DraftStatus::Approved | DraftStatus::Posted)
    }
}

string_enum! {
    /// The GitHub review event an approved draft is to be posted as.
    ReviewEvent as "event" {
        Comment => "comment",
        RequestChanges => "request_changes",
        Approve => "approve",
    }
}

string_enum! {
    /// How far the one ticket covering a review's held-back nits has got.
    NitTicketStatus as "nit_ticket_status" {
        NotRequested => "none",
        Requested => "requested",
        Filed => "filed",
    }
}

string_enum! {
    /// What a review needs an agent to do next.
    ///
    /// **This is a published interface.** The Locus dispatcher polls `work list` and is
    /// written against these four strings, so they are named here once and nothing
    /// formats one by hand.
    ///
    /// The four are exhaustive and mutually exclusive by construction: [`WorkKind`] is
    /// decided by one total function over the draft's status and layer 2, so a review
    /// has at most one. A review waiting on the developer has none, which is the whole
    /// point — this is the list of what an *agent* is to do.
    WorkKind as "kind" {
        /// No brief has been written, and no draft is waiting on the developer — so
        /// either there is no draft at all, or one a session left at `drafting`. An agent
        /// should start reviewing. This is the state `POST /reviews` leaves a review in
        /// when the developer pastes a pull request link into the dashboard, and the one
        /// a session that died before writing a brief leaves behind.
        ReviewRequested => "review_requested",
        /// Layer 2 is settled — the developer confirmed the brief, or it was recorded as
        /// needing no confirmation — and no draft is waiting on the developer. An agent
        /// should carry on past layer 2.
        BriefSettled => "brief_settled",
        /// The developer sent the draft back. An agent should revise it, reading the
        /// note.
        DraftSentBack => "draft_sent_back",
        /// The developer approved the draft and nothing has reported it posted. An agent
        /// should post it and then run `draft posted`.
        DraftApproved => "draft_approved",
        /// The developer asked for a fresh session, because the strip said this review's
        /// session is gone. A dispatcher should confirm with Allele that it is gone, then
        /// start one that reads the record and carries on, or decline with
        /// `review-desk review fresh-session --declined`.
        FreshSessionRequested => "fresh_session_requested",
        /// The developer asked for this review's held-back findings to be filed as one
        /// ticket, and nothing has reported it filed. An agent should file it and then
        /// record the ticket with `review-desk review nit-ticket --ticket`.
        ///
        /// **Review Desk files no ticket**, for the same reason it posts no review: it
        /// owns the record and the session performs the outward act. Added by DEV-877,
        /// which is where "ticket what is left, and approve" records the request.
        NitsToTicket => "nits_to_ticket",
    }
}

string_enum! {
    /// How layer 2 came to be settled.
    ///
    /// **`Waived` exists so that nothing downstream can mistake one for the other.** A
    /// brief recorded as needing no confirmation produces the same `brief_settled` item
    /// as one the developer confirmed, and without this field a dispatcher's ledger, and
    /// every log after it, would say the developer confirmed a review nobody looked at.
    /// The reason the caller gave is on the brief.
    SignOff as "sign_off" {
        /// The developer confirmed the brief.
        Developer => "developer",
        /// An agent recorded the brief as needing no confirmation, and said why.
        Waived => "waived",
    }
}

string_enum! {
    /// The seven layers of a review, in order. A layer's number fixes its name, which
    /// is why only the number is stored.
    ReviewLayerName as "layer" {
        Lint => "lint",
        Understand => "understand",
        Alternatives => "alternatives",
        SolutionMap => "solution_map",
        CodeReview => "code_review",
        Draft => "draft",
        Harvest => "harvest",
    }
}

impl ReviewLayerName {
    /// How many layers a review has. Stated once, here, so no caller carries a 7 of
    /// its own.
    pub const COUNT: i64 = 7;

    /// The layer with this number, from 1.
    pub fn for_number(number: i64) -> Result<Self, StoreError> {
        usize::try_from(number)
            .ok()
            .and_then(|number| number.checked_sub(1))
            .and_then(|index| Self::ALL.get(index))
            .copied()
            .ok_or_else(|| StoreError::InvalidValue {
                field: "layer",
                value: number.to_string(),
                expected: format!("a layer number from 1 to {}", Self::COUNT),
            })
    }

    /// This layer's number, from 1.
    pub fn number(&self) -> i64 {
        Self::ALL
            .iter()
            .position(|name| name == self)
            // ALL is this enum's own variants, so the position is always there.
            .map_or(0, |index| index as i64 + 1)
    }
}

string_enum! {
    /// What a layer is doing.
    ///
    /// `waiting_on_you` is the developer's turn, and is what the Inbox groups on.
    /// `skipped` is a layer deliberately not run, which a derived status could never
    /// tell apart from one that has not started.
    ReviewLayerState as "state" {
        Pending => "pending",
        Running => "running",
        Done => "done",
        WaitingOnYou => "waiting_on_you",
        Failed => "failed",
        Skipped => "skipped",
    }
}

impl ReviewLayerState {
    /// Whether this state is the step being got on with: the agent working at it, or the
    /// developer being waited on.
    ///
    /// **The two together, because both are time the review is inside this step** — which
    /// is what "how long did each step take" asks. Which of the two it was is the split
    /// between time with the agent and time waiting on the developer, and
    /// [`ReviewTimings`] serves that separately rather than folding it in here.
    pub fn is_being_worked(&self) -> bool {
        matches!(
            self,
            ReviewLayerState::Running | ReviewLayerState::WaitingOnYou
        )
    }

    /// Whether this state is a step finished with: it ran, or it was deliberately not run.
    ///
    /// `pending` is not one of these, and that is the distinction the stored state exists
    /// to make: a step nothing has started is not a step that was skipped.
    pub fn is_finished(&self) -> bool {
        matches!(
            self,
            ReviewLayerState::Done | ReviewLayerState::Failed | ReviewLayerState::Skipped
        )
    }
}

/// How widely a rule applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleScope {
    /// Applies to every repository.
    Global,
    /// Applies to one repository, as `owner/repo`.
    Repo(String),
}

impl RuleScope {
    /// The text stored in the `scope` column.
    pub fn as_str(&self) -> &'static str {
        match self {
            RuleScope::Global => "global",
            RuleScope::Repo(_) => "repo",
        }
    }

    /// The repository this is scoped to, if any.
    pub fn repo(&self) -> Option<&str> {
        match self {
            RuleScope::Global => None,
            RuleScope::Repo(repo) => Some(repo),
        }
    }

    /// Rebuild a scope from its two stored columns.
    pub fn from_columns(scope: &str, repo: Option<String>) -> Result<Self, StoreError> {
        match (scope, repo) {
            ("global", _) => Ok(RuleScope::Global),
            ("repo", Some(repo)) => Ok(RuleScope::Repo(repo)),
            // "repo" is a valid scope, so blaming the scope column here would be both
            // wrong and self-contradictory. The fault is the missing repository.
            ("repo", None) => Err(StoreError::InvalidValue {
                field: "scope_repo",
                value: String::new(),
                expected: "a repository as owner/repo, because the scope is repo".to_string(),
            }),
            (other, _) => Err(StoreError::InvalidValue {
                field: "scope",
                value: other.to_string(),
                expected: "global, repo".to_string(),
            }),
        }
    }
}

/// One code review of one pull request at one head commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub id: i64,
    /// The repository as `owner/repo`.
    pub repo: String,
    /// The pull request number.
    pub pr: i64,
    /// The head commit reviewed.
    pub head_sha: String,
    /// Which round of review this is on that pull request, from 1.
    pub round: i64,
    /// The pull request's title.
    pub title: Option<String>,
    /// The Linear ticket, opaque.
    pub ticket_id: Option<String>,
    /// Where that ticket is, as the session was told.
    ///
    /// **Given, never derived.** `ticket_id` is opaque and the tracker is the session's
    /// knowledge, so this is an address somebody passed or it is `None`. Always `https`:
    /// see [`crate::Store::set_review_facts`], which refuses anything else.
    pub ticket_url: Option<String>,
    /// Additions plus deletions, as the caller supplied them.
    pub changed_lines: Option<i64>,
    /// What the review did not look at, in the reviewer's own words.
    pub not_checked: Option<String>,
    /// The Allele session that ran it.
    pub session_id: Option<String>,
    /// The Locus dispatcher ledger entry.
    pub ledger_id: Option<String>,
    /// The review posted on GitHub.
    pub github_review_id: Option<String>,
    /// What the pull request was last seen to be. `None` means the harvester has never
    /// looked.
    pub pr_state: Option<PrState>,
    /// When the pull request reached that state: merged or closed at. `None` while it
    /// is open.
    pub pr_state_at: Option<Timestamp>,
    /// When the harvester last read this review's outcomes back from GitHub.
    pub harvested_at: Option<Timestamp>,
    /// How far the one ticket covering this review's held-back nits has got.
    pub nit_ticket_status: NitTicketStatus,
    /// The ticket those nits were filed as, opaque.
    pub nit_ticket_id: Option<String>,
    pub nit_ticket_requested_at: Option<Timestamp>,
    pub nit_ticket_filed_at: Option<Timestamp>,
    /// When the developer dismissed this review, or `None` while it is in play.
    ///
    /// A dismissed review is out of the queue, out of the work list and out of the
    /// Reviews list's default view, and everything under it is kept — see migration 17.
    pub dismissed_at: Option<Timestamp>,
    /// Why it was dismissed, in the developer's own words.
    ///
    /// Written with `dismissed_at` and never without it: a dismissal with no reason is
    /// refused, because a review hidden silently is one nobody can later say why they hid.
    pub dismissed_reason: Option<String>,
    /// Why this pull request is out of play, or `None` while it is in play.
    ///
    /// Out of the queue and out of the work list, and back in both the moment it is
    /// cleared — see [`OutOfPlay`] and migration 19. **A fact about the pull request**, so
    /// every round of it carries the same value: "no round holds one" is what makes the
    /// return unambiguous, with no stale value on an early round able to outvote it.
    pub out_of_play: Option<OutOfPlay>,
    /// When it went out of play. Written with `out_of_play` and cleared with it.
    pub out_of_play_at: Option<Timestamp>,
    /// When anything last wrote to this review.
    ///
    /// **Every write moves it; no read does.** It is how long a session has been silent,
    /// which is the nearest thing Review Desk can say about whether one is still alive —
    /// Allele owns that fact and tells this store nothing. `None` is a review nothing has
    /// written to since the record started keeping this, which is every review from before
    /// DEV-890 and is not the same answer as a long time ago.
    pub last_activity_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

impl Review {
    /// Whether this review's pull request was finished with at the last harvest, and
    /// so should not be fetched again.
    pub fn is_settled(&self) -> bool {
        self.pr_state.is_some_and(|state| state.is_settled())
    }

    /// Whether the developer has dismissed this review.
    pub fn is_dismissed(&self) -> bool {
        self.dismissed_at.is_some()
    }

    /// Whether this review's pull request is out of play: draft, or its request withdrawn.
    pub fn is_out_of_play(&self) -> bool {
        self.out_of_play.is_some()
    }
}

/// How a review came to leave the desk, for a reader listing one.
///
/// **Dismissed and finished are told apart everywhere a review is listed**, which is
/// DEV-957's own criterion, and this is the one answer both the Reviews list and the draft
/// page read. The order of the two arms is the decision: a review the developer dismissed
/// and whose pull request later merged reads as **dismissed**, because the issue says a
/// dismissed review that then merges stays dismissed — the dismissal is something somebody
/// did, and the merge is something that happened to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftTheDesk {
    /// The developer dismissed it, with a reason on the review.
    Dismissed,
    /// Its pull request merged or closed, so no round of it can be posted.
    Finished,
    /// Its pull request is a draft, or its review request was withdrawn.
    ///
    /// **Not a filter position either**, for [`LeftTheDesk::Superseded`]'s reason and one
    /// more of its own: a pull request out of play is coming back, so hiding its review
    /// from the Reviews list would make the one row that explains where the review went
    /// the one row nobody can find. It leaves the *queue* — see `IN_PLAY` — and the list
    /// draws it under In play with the reason.
    ///
    /// **Below dismissed and finished, above superseded.** A review the developer
    /// dismissed stays dismissed, and a merged pull request is finished however it was
    /// marked on the way there, because both of those are answers nothing takes back.
    OutOfPlay,
    /// An unposted round a newer round of the same pull request has replaced.
    ///
    /// **Not a filter position, and the Reviews list draws it under In play.** A superseded
    /// round is on a pull request that is still in play and is still the record of a review
    /// somebody ran; what it is not is anybody's turn. Added so a row can say that: without
    /// it the list read "Draft · waiting on you" over a round the store refuses all four
    /// acts on, which is the contradiction this issue fixed for the other two.
    Superseded,
}

string_enum! {
    /// Which reviews a list of reviews is being asked for.
    ///
    /// **The default is the ones in play, and it is the only safe default.** A caller
    /// that had never heard of a dismissal or of a finish — the queue's groups, the work
    /// list the dispatcher polls — must not be handed a review that has left the desk, so
    /// the absence of a choice is the narrow view rather than "everything".
    ///
    /// **Four positions rather than three, because there are two ways off the desk.** It
    /// was `DismissedReviews` with `excluded`, `only` and `included` until DEV-957, and
    /// a fourth value named `finished` on a filter named `dismissed` would have been the
    /// parameter's own name telling the reader something untrue. The two are told apart
    /// everywhere a review is listed, which is that issue's own criterion, and a filter
    /// that could not name one of them is where that promise would break first.
    ReviewsShown as "show" {
        /// Neither dismissed nor finished. What the Reviews list draws by default.
        InPlay => "in_play",
        /// Only the ones the developer dismissed, which is the filter DEV-945 asks for.
        Dismissed => "dismissed",
        /// Only the ones whose pull request merged or closed — DEV-957's filter.
        Finished => "finished",
        /// All of them, for a reader who wants the whole record on one page.
        Everything => "everything",
    }
}

// Written out rather than derived, which clippy would rather it were: the derive list
// belongs to `string_enum!` and that macro takes no default variant, so `#[default]` on
// `InPlay` would be an attribute with no `#[derive(Default)]` to answer it. Teaching the
// macro a default for the one set that wants one is a change to every closed set in the
// crate.
#[allow(clippy::derivable_impls)]
impl Default for ReviewsShown {
    fn default() -> Self {
        ReviewsShown::InPlay
    }
}

/// Why nothing on this review may be signed off, or `None` when it may.
///
/// **One answer, read by the guard and by the page.** The four acts that need an agent
/// afterwards are refused on exactly the reviews this names, and the draft page draws its
/// sentence from the same value — so a page cannot offer a sign-off the API refuses, which
/// is the failure `Store::refuse_if_dismissed`'s own comment describes from the other
/// side. (Plain, not a link: that guard is `pub(crate)`, so a link to it does not resolve
/// and `cargo doc` says so.)
///
/// **The order of the variants is the order they are asked in**, and each ordering is a
/// decision:
///
/// | Both true | Says | Why |
/// | -- | -- | -- |
/// | dismissed and merged | dismissed | the issue's rule: a dismissed review that then merges stays dismissed |
/// | merged and superseded | merged | the pull request is over, so which round is newest no longer matters |
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum NotForSigning {
    /// The developer dismissed this review, and no session will act on it.
    Dismissed,
    /// Its pull request merged or closed, so nothing of it can be posted.
    Finished {
        /// Merged or closed. Never [`PrState::Open`]: an open pull request is not this.
        how: PrState,
        /// When it reached that state, when GitHub said. `None` is a date nobody holds,
        /// and the sentence then says the pull request merged without naming the day.
        at: Option<Timestamp>,
    },
    /// A newer round of the same pull request exists and this round was never posted.
    Superseded {
        /// The newest round of the pull request, which is the one that can still post.
        by_round: i64,
    },
    /// An older version of this round's draft is on GitHub: its approval ended while it was
    /// being sent (DEV-2072). The review's `github_review_id` says which one it is.
    OlderOnGithub,
}

/// A review to create.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NewReview {
    pub repo: String,
    pub pr: i64,
    pub head_sha: String,
    pub round: i64,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub ticket_id: Option<String>,
    #[serde(default)]
    pub ticket_url: Option<String>,
    #[serde(default)]
    pub changed_lines: Option<i64>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub ledger_id: Option<String>,
    #[serde(default)]
    pub github_review_id: Option<String>,
}

/// What [`Store::open_review`] did, in one word a caller can branch on.
///
/// **Four values, because `created` and `head_moved_from` could not say which of four
/// things happened without the caller comparing them.** DEV-962 asks for the answer to be
/// "explicitly enough for a dispatcher to branch on", and a dispatcher reading
/// `created: false, head_moved_from: null` had to know that it meant "the commit was
/// already reviewed" rather than "nothing needed doing" — two different instructions for
/// what to do next. The two older fields are still served and still mean what they always
/// meant; this is the field to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenedAction {
    /// A round was opened: the pull request had none, or its newest round has posted.
    Created,
    /// The newest round was unposted, so its head moved to this commit. The session
    /// working on it, if there is one, re-reads the delta; it is the same round and the
    /// same review.
    HeadMoved,
    /// This commit is already the one the review handed back is of. Nothing was written.
    Unchanged,
    /// The caller said the pull request's own diff against its base is unchanged, so the
    /// commits only brought the base branch in. Nothing moved and nobody is woken; the
    /// record notes that they arrived.
    DiffUnchanged,
}

/// A review opened for a head commit: the one that was already there, the one whose head
/// moved to it, or a new round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenedReview {
    pub review: Review,
    /// True when this call created the review, false when it was already on the record.
    /// A caller that needs to know which happened should not have to read the round and
    /// guess.
    pub created: bool,
    /// The commit this review used to be of, when this call moved it to the one asked
    /// for; `None` when the head did not move.
    ///
    /// Set exactly when [`OpenedAction::HeadMoved`] is the action, which since DEV-962 is
    /// any unposted newest round rather than only an unstarted one: the review handed back
    /// is the round that was already there, now of a newer commit. `None` for the other
    /// three actions — including `DiffUnchanged`, where the head deliberately did not
    /// move.
    #[serde(default)]
    pub head_moved_from: Option<String>,
    /// Which of the four things happened. The field to branch on; the two above are kept
    /// for callers written before it existed.
    pub action: OpenedAction,
}

/// Who has a review: the open row of `review_takings`, with its Mac's name -- DEV-2002.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Taken {
    /// This taking. A later one of the same review has another id.
    pub id: i64,
    /// The Mac's id, or `None` while the Mac with the records has never been joined.
    pub mac: Option<String>,
    /// What to call it.
    pub mac_name: String,
    /// Whether whoever asked is on that Mac.
    pub same_mac: bool,
    /// The Allele project and workspace of the dispatcher, or `None` outside Allele.
    pub project: Option<String>,
    pub workspace: Option<String>,
    /// Its session. In Allele it is only shown: it changes after `/clear`.
    pub session: Option<String>,
    pub taken_at: Timestamp,
}

impl Taken {
    /// Where it is, for whoever asked: `Laptop`, or another session on their own Mac.
    pub fn by_whom(&self) -> &str {
        if self.same_mac {
            "another session on this Mac"
        } else {
            &self.mac_name
        }
    }

    /// The dispatcher in a few words: `bakery/9f2c1a7b`, or its session outside Allele.
    pub fn agent(&self) -> String {
        match (&self.project, &self.workspace, &self.session) {
            (Some(project), Some(workspace), _) => format!("{project}/{workspace}"),
            (None, Some(workspace), _) => workspace.clone(),
            (_, None, session) => format!("session {}", session.as_deref().unwrap_or("unknown")),
        }
    }
}

/// What became of a call that wanted a review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TakeOutcome {
    /// It was free, and this call took it.
    Taken,
    /// This dispatcher had it already. Nothing was taken twice.
    AlreadyYours,
    /// Somebody else has it, on another Mac or another dispatcher on this one.
    Held,
}

/// The answer to a dispatcher that wants a review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakenReview {
    pub outcome: TakeOutcome,
    /// Who has it now, which is the caller unless `outcome` is [`TakeOutcome::Held`].
    pub taken: Taken,
    pub review: Review,
    /// Whether anybody has begun on it, as on `review open`: work that somebody started by
    /// hand, or that a session left behind. Look at that session before starting another.
    pub started: bool,
    /// As on [`OpenedReview`]. False and `None` when somebody else has the review.
    pub created: bool,
    pub head_moved_from: Option<String>,
}

/// What the caller knows about the pull request's own diff at the head commit it is
/// opening.
///
/// **Review Desk cannot work this out and will not try.** It reads no git and no GitHub, so
/// the one caller that has compared the pull request's diff against its base is the one
/// watching GitHub. DEV-962 asks for exactly this: "If Review Desk can't compute the diff
/// itself without GitHub writes, accept a flag or field from the caller".
///
/// **Two values rather than three.** "The diff changed" and "nobody said" lead to the same
/// act — the head moves — so a third value would be a distinction the behaviour does not
/// make. What the record keeps is the event, not the caller's assertion about the diff: see
/// [`HeadUpdateKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffAtHead {
    /// Nobody said. Every `review open` written before DEV-962 means this.
    #[default]
    Unsaid,
    /// The caller compared the pull request's own diff against its base and it is
    /// unchanged, so these commits only brought the base branch in.
    Unchanged,
}

/// What a review holds that somebody would lose: the brief, the findings, the draft, and
/// the review posted on GitHub.
///
/// **One answer to one question, asked in three places.** "Does this review hold
/// anything?" decides whether [`Store::delete_review`] is allowed at all, what the
/// refusal says when it is not, and — with one further question beside it — whether
/// [`Store::open_review`] may move a round's head. Separate judgements would be separate
/// chances for the page to offer a delete the API refuses.
///
/// **The fourth is `github_review_id`, and leaving it out was a hole.** DEV-945 names
/// three things, and three is right for a review that has only ever been written through
/// Review Desk. A review posted with `review link --github-review` holds none of them —
/// the process ran outside, which `posted_reviews_awaiting_author` admits by name and the
/// Reviews list draws as "posted" — so a delete would have removed the record that a
/// review was posted on that pull request at all, which is the opposite of "a row that
/// should never have existed". Found by a review of this branch.
///
/// **`harvested_at` is not a fifth**, and that is not an oversight: the harvest sweep
/// reads every review whose pull request is open, including one nobody has started, and
/// marks it read. A stamp saying Review Desk looked at GitHub is not work the developer
/// would lose.
///
/// **The layers are deliberately not counted either.** A session that wrote layer 1 and
/// died left a running step and nothing else, and a layer row is a note about what a
/// session was doing rather than something a delete would lose. It *does* stop a head
/// moving — see [`Store::latest_unstarted_round`], which is the question beside this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewWork {
    pub has_brief: bool,
    pub findings: i64,
    pub has_draft: bool,
    pub is_posted: bool,
}

impl ReviewWork {
    /// Whether the review holds any of the four.
    pub fn started(&self) -> bool {
        self.has_brief || self.findings > 0 || self.has_draft || self.is_posted
    }

    /// Whether it holds one thing or several, for "lose that" or "lose them".
    ///
    /// **Things, not kinds of thing.** Four findings are four things, so a review holding
    /// only those takes "them" — which is the fault the page made twice before this was
    /// one function: first by testing the rendered sentence for " and ", then by counting
    /// the kinds.
    pub fn is_one_thing(&self) -> bool {
        i64::from(self.has_brief)
            + self.findings
            + i64::from(self.has_draft)
            + i64::from(self.is_posted)
            == 1
    }

    /// "that" or "them", for the refusal's own sentence.
    pub fn lost(&self) -> &'static str {
        if self.is_one_thing() {
            "that"
        } else {
            "them"
        }
    }

    /// The four in words, for a refusal that has to say what it is protecting: "a brief,
    /// 4 findings and a draft".
    ///
    /// Empty when nothing is there, which no caller prints: a refusal is only ever
    /// composed when [`ReviewWork::started`] is true.
    pub fn in_words(&self) -> String {
        let mut held: Vec<String> = Vec::new();
        if self.has_brief {
            held.push("a brief".to_string());
        }
        if self.findings == 1 {
            held.push("1 finding".to_string());
        } else if self.findings > 1 {
            held.push(format!("{} findings", self.findings));
        }
        if self.has_draft {
            held.push("a draft".to_string());
        }
        if self.is_posted {
            held.push("the review it posted on GitHub".to_string());
        }
        match held.as_slice() {
            [] => String::new(),
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        }
    }
}

/// The ids of the other systems' records for a review. A field left `None` is left
/// as it was, so one call can set one id without clearing the others.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReviewLinks {
    #[serde(default)]
    pub session_id: Option<String>,
    /// The id of the Mac `session_id` is on: the caller's. Written with `session_id` and never
    /// without it.
    #[serde(default)]
    pub session_mac: Option<String>,
    #[serde(default)]
    pub ledger_id: Option<String>,
    #[serde(default)]
    pub github_review_id: Option<String>,
}

/// What the review understood before it read the diff. One per review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brief {
    pub review_id: i64,
    /// What problem the change is solving.
    pub problem: String,
    /// The source of the diagram, in whatever notation was used.
    pub diagram: Option<String>,
    /// The alternatives considered, as one opaque string.
    ///
    /// **Superseded by [`Brief::options`]**, which is what a screen can render. It is
    /// kept, and still written and read, because migration 4 must not destroy what a
    /// review already wrote here; nothing new should use it.
    pub option_map: Option<String>,
    /// The alternatives considered, written before the diff was read, in key order.
    pub options: Vec<BriefOption>,
    /// The verdict on the approach taken.
    pub approach_verdict: Option<String>,
    /// Where the problem statement came from and what the developer changed about it.
    pub provenance: Option<String>,
    /// When the developer confirmed it; `None` means they have not.
    pub confirmed_at: Option<Timestamp>,
    /// Who confirmed it. Only the developer signs off.
    pub confirmed_by: Option<Actor>,
    /// Whether the developer has to confirm this brief at all.
    ///
    /// True for every brief unless the caller said otherwise when it was written. It is
    /// the one place an agent decides a developer step is unnecessary, which is why
    /// [`crate::Store::put_brief`] refuses to move it from true to false.
    pub confirmation_required: bool,
    /// Why the caller said no confirmation was needed, in the caller's own words.
    ///
    /// `Some` exactly when `confirmation_required` is false. The threshold that decided
    /// it is the caller's — Review Desk does not hold one — so the reason is the only
    /// record of why a developer step was skipped.
    pub confirmation_not_required_because: Option<String>,
    /// The one headline sentence the Understand page opens with.
    ///
    /// **It states the answer**, which is why it is absent from
    /// [`crate::ProblemStatement`]: it is the one sentence that would anchor a fresh pair
    /// of eyes hardest.
    pub headline: Option<String>,
    /// How the system works today, in plain words — the context a newcomer needs.
    ///
    /// On 10 October 2026 this was mixed into `problem`, which is why the problem half
    /// could not be handed to anything on its own.
    pub how_it_works_today: Option<String>,
    /// The sub-caption above the before flow — "The shop counter takes wholesale orders".
    pub flow_before_caption: Option<String>,
    /// The sub-caption above the after flow.
    pub flow_after_caption: Option<String>,
    /// How it works today, as rows of one to three boxes.
    #[serde(default)]
    pub flow_before: Vec<BriefFlowRow>,
    /// How it works after the change, in the same shape.
    #[serde(default)]
    pub flow_after: Vec<BriefFlowRow>,
    /// What is wrong, numbered. The numbers the flows, the option verdicts and the
    /// solution parts refer to.
    #[serde(default)]
    pub problems: Vec<BriefProblem>,
    /// The one small supporting table, or `None` when the brief holds none.
    pub support_table: Option<BriefSupportTable>,
    /// The blind pass a session reported running, or `None` when none ran.
    ///
    /// **Review Desk runs none.** See [`Brief::blind_pass_state`] for the three states this
    /// and the options together distinguish.
    pub blind_pass: Option<BriefBlindPass>,
    /// The change in parts, in the order they are to be drawn.
    #[serde(default)]
    pub parts: Vec<BriefPart>,
    /// The choices the ticket left open, and the places the change departed from it.
    #[serde(default)]
    pub open_choices: Vec<BriefOpenChoice>,
    /// Where the description and the code disagree. Each names a finding.
    #[serde(default)]
    pub disagreements: Vec<BriefDisagreement>,
    pub updated_at: Timestamp,
}

impl Brief {
    /// Whether the developer has confirmed this brief.
    pub fn is_confirmed(&self) -> bool {
        self.confirmed_at.is_some()
    }

    /// Whether layer 2 is finished with: confirmed, or recorded as needing no
    /// confirmation.
    ///
    /// **Not the same question as [`Brief::is_confirmed`], and the difference is the
    /// point.** A screen asks whether the developer said yes. A review session, and the
    /// dispatcher reading `work list`, ask whether anything is still waiting at layer 2 —
    /// and a brief that needed no confirmation never was.
    pub fn is_settled(&self) -> bool {
        self.is_confirmed() || !self.confirmation_required
    }

    /// Whether a blind pass did not run, ran and recommended nothing, or ran.
    ///
    /// **Derived, never stored.** A stored answer could sit above an option list that
    /// contradicts it, which is the one thing a page showing both must not be able to do —
    /// the argument [`crate::ReviewProvenance::description_lint_passes`] makes for the
    /// description lint's verdict, applied again.
    pub fn blind_pass_state(&self) -> BlindPassState {
        if self.blind_pass.is_none() {
            return BlindPassState::NotRun;
        }
        let proposed = self.options.iter().any(|option| {
            matches!(
                option.proposed_by,
                OptionProposer::BlindPass | OptionProposer::Both
            )
        });
        if proposed {
            BlindPassState::Ran
        } else {
            BlindPassState::RanAndFoundNothing
        }
    }
}

/// A brief to store, replacing any brief already held for the review.
///
/// Unknown fields are refused. Every field but `problem` is optional, so a misspelled
/// `option_map` would otherwise deserialise to `None` and the record would quietly lose
/// what the review actually wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewBrief {
    pub problem: String,
    #[serde(default)]
    pub diagram: Option<String>,
    /// Superseded by `options`. Giving both is refused rather than merged: they are two
    /// spellings of one fact, and nothing could say which the review meant.
    #[serde(default)]
    pub option_map: Option<String>,
    #[serde(default)]
    pub options: Vec<BriefOption>,
    #[serde(default)]
    pub approach_verdict: Option<String>,
    #[serde(default)]
    pub provenance: Option<String>,
    /// Whether the developer has to confirm this brief. **Defaults to true**, and a
    /// brief already written as requiring confirmation cannot be rewritten as not
    /// requiring it.
    #[serde(default = "confirmation_is_required")]
    pub confirmation_required: bool,
    /// Why the caller says no confirmation is needed. Required when
    /// `confirmation_required` is false, and refused when it is true.
    #[serde(default)]
    pub confirmation_not_required_because: Option<String>,
    /// The one headline sentence. See [`Brief::headline`].
    #[serde(default)]
    pub headline: Option<String>,
    /// How the system works today, in plain words.
    #[serde(default)]
    pub how_it_works_today: Option<String>,
    #[serde(default)]
    pub flow_before_caption: Option<String>,
    #[serde(default)]
    pub flow_after_caption: Option<String>,
    /// How it works today, as rows of one to three boxes.
    #[serde(default)]
    pub flow_before: Vec<BriefFlowRow>,
    /// How it works after the change.
    #[serde(default)]
    pub flow_after: Vec<BriefFlowRow>,
    /// What is wrong, numbered. Anything referring to a number not written here is
    /// refused, naming the field and the number.
    #[serde(default)]
    pub problems: Vec<BriefProblem>,
    #[serde(default)]
    pub support_table: Option<BriefSupportTable>,
    /// The blind pass a session reported running. Review Desk runs none.
    #[serde(default)]
    pub blind_pass: Option<BriefBlindPass>,
    #[serde(default)]
    pub parts: Vec<BriefPart>,
    #[serde(default)]
    pub open_choices: Vec<BriefOpenChoice>,
    #[serde(default)]
    pub disagreements: Vec<BriefDisagreement>,
}

/// What `confirmation_required` is when a caller does not mention it.
///
/// A function rather than serde's `bool` default, which is `false`. A brief that silently
/// needed no confirmation because the field was misspelled — or because a caller on an
/// older version never sent it — would skip the developer's one act at layer 2, which is
/// the opposite of the safe answer.
fn confirmation_is_required() -> bool {
    true
}

/// **Hand-written, because `derive(Default)` would give `confirmation_required: false`.**
///
/// Nineteen call sites in this crate's tests build a `NewBrief` with
/// `..Default::default()`, and a derived default would quietly make every one of them a
/// brief needing no confirmation. The field whose whole purpose is to be hard to set must
/// not be settable by leaving something out.
impl Default for NewBrief {
    fn default() -> Self {
        NewBrief {
            problem: String::new(),
            diagram: None,
            option_map: None,
            options: Vec::new(),
            approach_verdict: None,
            provenance: None,
            confirmation_required: true,
            confirmation_not_required_because: None,
            headline: None,
            how_it_works_today: None,
            flow_before_caption: None,
            flow_after_caption: None,
            flow_before: Vec::new(),
            flow_after: Vec::new(),
            problems: Vec::new(),
            support_table: None,
            blind_pass: None,
            parts: Vec::new(),
            open_choices: Vec::new(),
            disagreements: Vec::new(),
        }
    }
}

/// One line of a stored hunk: what the pull request did to it, and its text.
///
/// **The text is stored exactly as the agent gave it.** Review Desk does not fetch code —
/// Patrick's rule — so this string is the only copy of that line there is, and a trim, a
/// re-wrap or a tab turned into spaces would be Review Desk inventing source it never
/// read. A line that is nothing but a space is a line that is nothing but a space.
///
/// The line *number* is not here. It is derivable from the hunk's `start_line` and the
/// markers above it, and storing both would let a row say line 58 is the fourth line of a
/// hunk that starts at 56. See [`FindingHunk::numbered_lines`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HunkLine {
    pub marker: HunkLineMarker,
    /// The line, verbatim, with no end-of-line character.
    pub text: String,
}

/// The lines around a finding, as the pull request changed them.
///
/// The same shape going in and coming out, for [`BriefOption`]'s reason: the store assigns
/// nothing here, so a second type would be the first type with the same fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindingHunk {
    /// The file the hunk is from, as the agent spelled it.
    ///
    /// Its own field rather than [`Finding::file`]'s: a finding can point at a call site
    /// and show the hunk it calls into, and nothing here should decide that the two are
    /// the same path.
    pub file: String,
    /// The number the hunk's first **numbered** line carries.
    ///
    /// A removed line carries no number, because it is not in the file any more — board
    /// A3's F6 opens on a removed line and still numbers from 58. So this is the number of
    /// the first added or unchanged line, whether or not that line is the first one.
    pub start_line: i64,
    /// The lines, in the order they are to be drawn.
    pub lines: Vec<HunkLine>,
}

impl FindingHunk {
    /// Each line with the number the page draws beside it, and `None` for a removed line.
    ///
    /// **This is the whole of the derivation, in one place.** An added or unchanged line
    /// takes the next number; a removed line takes none. Board A2's F1 starts at 56 and
    /// draws 56, 57, (blank), 58, 59, 60, 61, 62, 63 — this function, run over that hunk.
    pub fn numbered_lines(&self) -> Vec<(Option<i64>, &HunkLine)> {
        let mut next = self.start_line;
        self.lines
            .iter()
            .map(|line| match line.marker {
                HunkLineMarker::Removed => (None, line),
                _ => {
                    let number = next;
                    // Saturating, so that nothing here can panic or wrap. A hunk written
                    // through this crate cannot reach the end of `i64` —
                    // `finding_evidence::validate` refuses a start line that high — but
                    // this function also runs over rows read back from a database file,
                    // and it is read by a server. It does not get to panic over a number
                    // somebody put in the file by hand.
                    next = next.saturating_add(1);
                    (Some(number), line)
                }
            })
            .collect()
    }

    /// Whether this hunk draws a line with this number.
    ///
    /// What makes [`Finding::flagged_line`] checkable: a comment anchored to a line the
    /// hunk does not draw is a comment the page has nowhere to put.
    pub fn draws_line(&self, line: i64) -> bool {
        self.numbered_lines()
            .iter()
            .any(|(number, _)| *number == Some(line))
    }

    /// Whether this hunk is one the pull request's diff draws.
    ///
    /// **This is where the record answers "is the line inside the diff", and it is a
    /// reading of what is already stored rather than a field of its own.** The worker's
    /// brief has three branches and no fourth: a line `git diff -U3` draws is stored with
    /// its `added`, `removed` and `unchanged` markers; a line the change does not touch is
    /// read from `git show` and stored with **every** entry `unchanged`; and a finding with
    /// no file or no line stores no hunk at all. `git diff` never prints a hunk with no
    /// `+` and no `-` line in it, so a hunk carrying one of those markers came from the
    /// diff and a hunk carrying none did not.
    ///
    /// That is also the safe direction to be wrong in. GitHub refuses a review whose
    /// comment is anchored outside the diff, and it refuses the whole call — so a hunk
    /// this reads as not drawn posts its finding as a section in the body, which always
    /// renders, while the other mistake would lose the review.
    pub fn drawn_by_the_diff(&self) -> bool {
        self.lines
            .iter()
            .any(|line| line.marker != HunkLineMarker::Unchanged)
    }
}

/// Where GitHub can hang this finding's inline comment.
///
/// The path is the **hunk's** file rather than the finding's: `flagged_line` is a line of
/// the hunk, numbered from the hunk's own `start_line`, and a finding is allowed to point
/// at one file and show the code of another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingAnchor {
    pub path: String,
    pub line: i64,
}

impl FindingAnchor {
    /// Which side of the diff the comment sits on, and it is always this one.
    ///
    /// A removed line carries no number in this record — [`FindingHunk::numbered_lines`] —
    /// so a flagged line is always a line still in the file, which is GitHub's right-hand
    /// side. The worker's brief says the same thing from the other end: where a finding is
    /// about a line the change deleted, the line to flag is the one that replaced it.
    pub const SIDE: &'static str = "RIGHT";
}

/// One thing the review found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub review_id: i64,
    /// **Stable across every round of the pull request, from 1. This is the id a person
    /// quotes, and it is the finding's identity.**
    ///
    /// A carried finding keeps the number it had — F2 in round 1 is F2 in round 3 — and a
    /// new finding takes the next number unused on the pull request, so no two findings of
    /// one pull request share a number. That is what makes [`Finding::introduced_by_seq`]
    /// able to name a finding with a number alone.
    ///
    /// Findings written before migration 7 were numbered within their review, so two
    /// rounds of one pull request may hold the same number. Such a round has no links and
    /// reads as a first round.
    pub seq: i64,
    /// Which lens found it.
    pub lens: String,
    pub severity: Severity,
    pub file: Option<String>,
    pub line: Option<i64>,
    /// The commit [`Finding::line`] was measured on — and with it the flagged line and the
    /// hunk, which are counted against the same commit and carried together.
    ///
    /// **A line number without its commit is not an address.** The permalink a review
    /// composes is `blob/{sha}/{path}#L{line}`, and until DEV-978 the `{sha}` was the
    /// review's current head — which drifts from the line two ways. A carry copies a
    /// round-one line into round two by design, and since DEV-962 an unposted round's head
    /// moves without a new round opening. Either way line 40 of one commit is a different
    /// line of a different file at the next, and the link said nothing about it.
    ///
    /// **`None` is a row written before the column existed**, and nothing invents a value
    /// for one: its link is composed from the review's head exactly as it is today, and the
    /// page says the *commit was not recorded* rather than letting that fallback read as a
    /// measurement. Not that the line was never measured, which is a different claim and an
    /// untrue one — the line was measured, and what is missing is which commit on.
    pub line_sha: Option<String>,
    /// What is claimed to be wrong.
    pub claim: String,
    /// The one line a row of the code review page carries — "A retried delivery carries
    /// no idempotency key".
    ///
    /// **`None` is the normal state and not a defect.** Nothing writes one yet; a page with
    /// no title clamps the claim to two lines instead, which is the honest rendering of a
    /// finding nobody has titled. Defaulting this to the claim would make the two
    /// indistinguishable afterwards.
    ///
    /// Not the same thing as the draft block's title, which exists only once a draft has
    /// been written and is what gets posted. This is read before that.
    pub title: Option<String>,
    /// What supports the claim.
    pub evidence: Option<String>,
    pub disposition: Disposition,
    /// Why it was held back or suppressed.
    pub disposition_reason: Option<String>,
    /// The rule this finding was raised under, if any. The citation the whole feedback
    /// loop runs through: without it a rule cannot be said to be cited or stale.
    pub rule_id: Option<i64>,
    /// The rulebook's rule it was raised under, by its key, `R7`. Never beside a `rule_id`,
    /// which names a rule in this record.
    pub rule_key: Option<String>,
    /// The GitHub review comment this finding was posted as, set by
    /// `review-desk finding link`. Without it the harvester cannot find the finding's
    /// thread, so it is skipped for replies and resolution.
    pub github_comment_id: Option<String>,
    /// The lines around the finding, as the pull request changed them. `None` for a
    /// finding that was written with only a file and a line, which still displays.
    pub hunk: Option<FindingHunk>,
    /// The line within the hunk the inline comment attaches to.
    pub flagged_line: Option<i64>,
    /// The comment as it will be posted on that line.
    ///
    /// **Not the claim.** The claim is what the record says is wrong; this is what the
    /// author reads on GitHub, in the second person, and board A2 captions it "as it will
    /// post" to say exactly that.
    pub inline_comment: Option<String>,
    /// The consequence, in a sentence or two.
    pub why_it_matters: Option<String>,
    /// The proof as text — test output, two logged keys — stored verbatim.
    pub proof: Option<String>,
    /// The plain caption drawn beneath the proof — "A throwaway test, not committed."
    ///
    /// Its own field rather than more of [`Finding::proof`], because the two are drawn
    /// differently: the proof is a monospace block and this is a sentence about it. Folded
    /// into `proof` it would render as though it were test output.
    pub proof_note: Option<String>,
    /// Whether that proof was reproduced or only read. `Unknown` when nothing said.
    pub verification: Verification,
    /// What would fix it.
    pub suggested_fix: Option<String>,
    /// Sibling code the fix should look like, in the order given.
    pub fix_references: Vec<String>,
    /// The items of the review's evidence run this finding cites, `E-12`, in the order
    /// given — DEV-1550. Empty when it cites none, which is every finding before migration 31.
    pub evidence_ids: Vec<String>,
    /// The earlier round this finding was carried from. `None` for a finding raised fresh
    /// in this round, and for every finding written before migration 7.
    ///
    /// The seq is not repeated here, because it cannot differ: a carried finding keeps its
    /// number, so this plus [`Finding::seq`] names the finding it continues.
    pub continues_review_id: Option<i64>,
    /// What became of this finding **in this round**.
    ///
    /// Not the same question as [`Finding::disposition`], which is what is to become of it
    /// in this round's draft. A finding can be `fixed` and so in no draft at all.
    pub round_status: RoundStatus,
    /// Who decided that status. `None` while nothing has been decided.
    pub round_status_by: Option<DecidedBy>,
    /// How it was checked, in the checker's own words — "their new test fails with the fix
    /// reverted".
    pub round_status_checked: Option<String>,
    pub round_status_at: Option<Timestamp>,
    /// The commit the status rests on: for a fixed finding, the commit that fixed it.
    pub round_status_commit: Option<String>,
    /// The commit a new finding is attributed to.
    pub introduced_by_commit: Option<String>,
    /// The earlier finding whose fix caused this one, by its number. A number alone is
    /// enough: after migration 7 a number is an identity across the whole pull request.
    pub introduced_by_seq: Option<i64>,
    /// **The message that suggested it**, by its number on this review, when the developer
    /// added it by accepting a session's suggestion or turning an answer into a finding —
    /// DEV-1334, migration 27. `None` for every finding a session raised itself.
    ///
    /// Provenance only. Adding it was the developer's act, and nothing here names a session:
    /// Patrick, 21 November 2026, "no session's name goes on a developer's decision".
    pub prompted_by: Option<i64>,
    pub created_at: Timestamp,
}

impl Finding {
    /// What the finding is called: its title, or its claim while nobody has written one.
    pub fn name(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.claim)
    }

    /// Whether this finding is posted as an open finding in this round's draft.
    ///
    /// **Two facts, and both have to hold**: the disposition says the draft is where it
    /// was headed, and the round status says it is still something this round has to say.
    /// A finding carried as `fixed`, `accepted`, `withdrawn` or `ticketed` is not posted
    /// as an open finding whatever its disposition — DEV-873 left a fixed finding carrying
    /// whatever disposition it was carried with, and this is where DEV-877 answers it.
    ///
    /// This is the one rule the composed body is filtered by, and
    /// [`crate::DraftSection::posted`] is this function read through a block.
    pub fn is_posted(&self) -> bool {
        self.disposition == Disposition::InDraft && self.round_status.is_open()
    }

    /// Where this finding's inline thread goes, or `None` when there is nowhere to hang
    /// one.
    ///
    /// **Four facts, all of them already on the record, and no new grading of anything.**
    /// The finding names a file; it names the line its comment attaches to; it carries a
    /// hunk; and that hunk is one the diff drew — [`FindingHunk::drawn_by_the_diff`] — and
    /// draws the flagged line. A finding that answers all four posts as a thread on the
    /// code; a finding that misses any of them keeps its section in the body, which is
    /// what the house style asks for a finding with nothing in the diff to anchor to.
    ///
    /// The file is required even though the hunk carries one of its own, because "a
    /// finding with no file" is the case the issue names: a correction to the pull
    /// request's description has no code to sit on, whatever else is stored beside it.
    pub fn anchor(&self) -> Option<FindingAnchor> {
        self.file.as_ref()?;
        let line = self.flagged_line?;
        let hunk = self.hunk.as_ref()?;
        if !hunk.drawn_by_the_diff() || !hunk.draws_line(line) {
            return None;
        }

        Some(FindingAnchor {
            path: hunk.file.clone(),
            line,
        })
    }
}

/// A finding to add to a review. The sequence number is assigned by the store.
///
/// Unknown fields are refused, for the same reason as [`NewBrief`]: a misspelled
/// `evidence` is a finding with no evidence, which is worse than a refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewFinding {
    pub lens: String,
    pub severity: Severity,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub line: Option<i64>,
    /// The commit `line` — and `flagged_line`, and the hunk — were measured on.
    ///
    /// **The session's to state, and null when it does not.** A line number is an address
    /// only against the commit it was counted on, and nothing in the store can work out
    /// which commit that was: the review's head is where the review *is*, and since
    /// DEV-962 it moves under a session that is still reading. See [`Finding::line_sha`].
    #[serde(default)]
    pub line_sha: Option<String>,
    pub claim: String,
    /// The one line the code review page's row carries. Optional, and blank is refused
    /// rather than stored: see [`Finding::title`].
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub evidence: Option<String>,
    /// Defaults to in draft, which is where a fresh finding starts.
    #[serde(default = "default_disposition")]
    pub disposition: Disposition,
    #[serde(default)]
    pub disposition_reason: Option<String>,
    /// The rule this finding was raised under, if any.
    #[serde(default)]
    pub rule_id: Option<i64>,
    /// The rule by what `rules list` shows for it: `R7` from the rulebook. The command line
    /// checks that it is in force before it gets here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// The lines around the finding, as the pull request changed them.
    #[serde(default)]
    pub hunk: Option<FindingHunk>,
    /// The line within the hunk the inline comment attaches to. Refused when a hunk is
    /// given and does not draw that line.
    #[serde(default)]
    pub flagged_line: Option<i64>,
    /// The comment as it will be posted on that line. Stored verbatim.
    #[serde(default)]
    pub inline_comment: Option<String>,
    /// The consequence. Stored verbatim.
    #[serde(default)]
    pub why_it_matters: Option<String>,
    /// The proof as text. Stored verbatim.
    #[serde(default)]
    pub proof: Option<String>,
    /// The plain caption drawn beneath the proof. Stored verbatim.
    #[serde(default)]
    pub proof_note: Option<String>,
    /// Whether the proof was reproduced or only read. Defaults to unknown.
    #[serde(default = "default_verification")]
    pub verification: Verification,
    /// What would fix it. Stored verbatim.
    #[serde(default)]
    pub suggested_fix: Option<String>,
    /// Sibling code the fix should look like. A blank reference is refused.
    #[serde(default)]
    pub fix_references: Vec<String>,
    /// The evidence items it cites, `E-12`. Each must be in the review's evidence run.
    #[serde(default)]
    pub evidence_ids: Vec<String>,
    /// The commit this finding is attributed to — "introduced by a41c9e2".
    #[serde(default)]
    pub introduced_by_commit: Option<String>,
    /// The earlier finding whose fix caused this one, by its number.
    ///
    /// Checked against the pull request's findings on the way in, so a typo is a refusal
    /// naming the number rather than a finding attributed to one that was never raised.
    #[serde(default)]
    pub introduced_by_seq: Option<i64>,
}

fn default_disposition() -> Disposition {
    Disposition::InDraft
}

/// What `verification` is when a caller does not mention it.
///
/// Hand-written for [`default_disposition`]'s reason, and for a second one: serde's default
/// for an enum is its first variant, which here would be `reproduced`. A caller that said
/// nothing about its method would have the record claim it ran the code.
fn default_verification() -> Verification {
    Verification::Unknown
}

/// **Hand-written, because `derive(Default)` would get two fields wrong.**
///
/// It would give `disposition: Disposition::InDraft` only by accident of declaration order
/// and `verification: Verification::Reproduced` outright — the first variant of each. The
/// same argument as [`NewBrief`]'s own hand-written default, and the same payoff: the call
/// sites in this crate's tests build a finding with `..Default::default()`, so a field
/// added here does not quietly change what any of them mean.
impl Default for NewFinding {
    fn default() -> Self {
        NewFinding {
            lens: String::new(),
            severity: Severity::Should,
            file: None,
            line: None,
            line_sha: None,
            claim: String::new(),
            title: None,
            evidence: None,
            disposition: default_disposition(),
            disposition_reason: None,
            rule_id: None,
            rule: None,
            hunk: None,
            flagged_line: None,
            inline_comment: None,
            why_it_matters: None,
            proof: None,
            proof_note: None,
            verification: default_verification(),
            suggested_fix: None,
            fix_references: Vec::new(),
            evidence_ids: Vec::new(),
            introduced_by_commit: None,
            introduced_by_seq: None,
        }
    }
}

/// What became of a finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub id: i64,
    pub review_id: i64,
    /// The finding's sequence number within the review.
    pub finding_seq: i64,
    pub kind: OutcomeKind,
    /// Who did it.
    pub actor: Actor,
    pub occurred_at: Timestamp,
    /// Anything worth saying beyond the kind.
    pub detail: Option<String>,
    /// The GitHub fact this was harvested from — a reply comment's id, a thread's root
    /// comment id, a commit — or `None` for an outcome recorded by hand. It is what
    /// makes a second harvest write nothing.
    pub harvest_key: Option<String>,
}

/// An outcome to record against a finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewOutcome {
    pub kind: OutcomeKind,
    pub actor: Actor,
    #[serde(default)]
    pub detail: Option<String>,
    /// When it happened. Defaults to now.
    #[serde(default)]
    pub occurred_at: Option<Timestamp>,
}

/// A finding, named by its review and sequence number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FindingRef {
    pub review_id: i64,
    pub seq: i64,
}

/// Something learned, that should stop a finding recurring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: i64,
    /// What the rule says.
    pub statement: String,
    /// The failure it prevents. A rule without one is a preference.
    pub prevents: String,
    pub scope: RuleScope,
    pub stage: RuleStage,
    /// The review it came out of.
    pub origin_review_id: Option<i64>,
    /// The findings it came out of.
    pub origin_findings: Vec<FindingRef>,
    /// Why the app proposed it, with the count behind it. Set on proposals.
    pub why_proposed: Option<String>,
    /// The free line shown under the statement: a staleness note, an accepted
    /// exception, or the reason the rule was last moved between stages.
    pub note: Option<String>,
    /// When a finding last cited it. `None` means never.
    pub last_cited_at: Option<Timestamp>,
    /// When to ask about it again, set by keeping it for longer. Until then it is not
    /// shown as stale.
    pub review_again_at: Option<Timestamp>,
    pub created_at: Timestamp,
    /// When it was last changed: created, promoted, dismissed, retired or deferred.
    pub updated_at: Timestamp,
}

/// A rule to create.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewRule {
    pub statement: String,
    pub prevents: String,
    pub scope: RuleScope,
    pub stage: RuleStage,
    #[serde(default)]
    pub origin_review_id: Option<i64>,
    #[serde(default)]
    pub origin_findings: Vec<FindingRef>,
    #[serde(default)]
    pub why_proposed: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// A whole review, as a reader wants it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FullReview {
    pub review: Review,
    /// All seven layers, in order, whether or not each has been written.
    pub layers: Vec<ReviewLayer>,
    pub brief: Option<Brief>,
    pub findings: Vec<Finding>,
    pub outcomes: Vec<Outcome>,
    /// The draft, once one has been written.
    pub draft: Option<Draft>,
}

/// The facts about a review that are not its identity.
///
/// A field left `None` is left as it was, for the reason [`ReviewLinks`] gives: one
/// call should be able to set the title without clearing what was not checked.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReviewFacts {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub ticket_id: Option<String>,
    /// Where that ticket is. `https` only; anything else is refused.
    #[serde(default)]
    pub ticket_url: Option<String>,
    #[serde(default)]
    pub changed_lines: Option<i64>,
    #[serde(default)]
    pub not_checked: Option<String>,
}

impl ReviewFacts {
    /// Whether this would change anything. A call that sets no fact is a mistake worth
    /// naming rather than reporting success for.
    ///
    /// **A ticket field that is nothing but whitespace is not a fact**, read through the
    /// one rule the writers read — [`crate::normalise::optional_fact`] — because this has
    /// to agree with them about what counts as one. `--ticket-url ""`
    /// from a shell whose variable was unset is the ordinary way that happens, and the
    /// store normalises it to "no address" rather than refusing it — so counting it here
    /// made `open_review_with` skip its early return, write nothing through the COALESCE,
    /// and still mark the review active. `last_activity_at` is what the queue reads for
    /// "last written to 4 min ago", so a flag that wrote nothing made a dormant review
    /// read as freshly touched.
    ///
    /// **All four read through the one rule, `title` and `not_checked` included.** They were
    /// left raw for several commits, on the argument that `--title ""` replacing a recorded
    /// title is a fault DEV-936 did not introduce. Two things changed that: the prose this
    /// branch added to the contract says "a fact left out is left as it was", which was then
    /// true of two fields and false of their two neighbours — an asymmetry a caller trips on
    /// and nothing explains — and the half-fix left exactly the data loss the ticket pair's
    /// own fix had just removed, one field over. One rule is both smaller and true.
    pub fn is_empty(&self) -> bool {
        let nothing =
            |held: &Option<String>| crate::normalise::optional_fact(held.as_deref()).is_none();
        nothing(&self.title)
            && nothing(&self.ticket_id)
            && nothing(&self.ticket_url)
            && self.changed_lines.is_none()
            && nothing(&self.not_checked)
    }
}

/// One alternative the review considered, written before the diff was read.
///
/// The same shape going in and coming out: there is nothing the store assigns, so a
/// second type would only be the first type with the same fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BriefOption {
    /// The letter the option is known by.
    pub key: String,
    pub title: String,
    pub argument_for: String,
    pub argument_against: String,
    /// Whether this is what the author built.
    pub chosen: bool,
    /// Who put it forward: the ticket, a blind pass, or both.
    ///
    /// **Defaults to the ticket**, and that is the honest answer rather than a
    /// convenience: Review Desk runs no blind pass and nothing had run one when the
    /// options already on the record were written, so there is nowhere else they could
    /// have come from.
    #[serde(default = "proposed_by_the_ticket")]
    pub proposed_by: OptionProposer,
    /// What this option does about each numbered problem, in problem order.
    #[serde(default)]
    pub verdicts: Vec<BriefOptionVerdict>,
}

/// What `proposed_by` is when a caller does not mention it.
fn proposed_by_the_ticket() -> OptionProposer {
    OptionProposer::Ticket
}

/// What one of a review's seven layers is doing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewLayer {
    pub review_id: i64,
    pub number: i64,
    /// Fixed by the number, and derived from it rather than stored.
    pub name: ReviewLayerName,
    pub state: ReviewLayerState,
    /// The short phrase shown after the layer's name — "passed", "3 options",
    /// "6 findings". Written by the layer that ran.
    pub detail: Option<String>,
    /// `None` for a layer nothing has written yet.
    pub updated_at: Option<Timestamp>,
    /// Every pass this layer has made, oldest first, derived from the append-only record
    /// of its state changes. Empty for a layer nothing has written.
    #[serde(default)]
    pub runs: Vec<ReviewLayerRun>,
    /// The facts this step recorded, in the order they were written. Empty for a step
    /// that recorded none, which is most steps and every step of a review from before
    /// migration 14.
    #[serde(default)]
    pub facts: Vec<LayerFact>,
}

/// One fact a step recorded: a label and a value, both short.
///
/// **This is what the note was trying to be.** A step's `detail` is one line on the trail
/// and is drawn on one line; the facts behind it are a list of pairs, which a card beside
/// the step can draw as two columns and a 150-pixel column never could.
///
/// Neither half is derived and neither is checked. "Problems" and "3" is what the session
/// said the step came to; Review Desk counts nothing to agree or disagree with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerFact {
    pub review_id: i64,
    /// Which of the review's seven steps this is a fact about.
    pub number: i64,
    /// Where it comes in the list, from 1. Assigned by the store from the order written.
    pub position: i64,
    /// The left column — "Problems", "Held for a ticket", "Blockers".
    pub label: String,
    /// The right column — "3", "8", "none; the second reader agrees".
    pub value: String,
}

/// A fact to record. Unknown fields are refused, for the reason [`NewBrief`] gives: a
/// misspelled `value` is a fact with nothing in it, which is worse than a refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewLayerFact {
    pub label: String,
    pub value: String,
}

impl ReviewLayer {
    /// How long this layer has taken, in seconds, over every pass it has made.
    ///
    /// **`None` is not zero.** It means no pass of this layer has both a start and a
    /// finish on the record — which is every finished layer of a review from before
    /// DEV-890, because the only time such a review holds is when the layer finished.
    /// A screen must say so rather than draw a nought.
    ///
    /// A pass still going is left out: a total that counted it would grow every time the
    /// page was reloaded, and "how long did it take" is a question about passes that are
    /// over.
    pub fn seconds(&self) -> Option<i64> {
        let measured: Vec<i64> = self
            .runs
            .iter()
            .filter_map(ReviewLayerRun::seconds)
            .collect();
        (!measured.is_empty()).then(|| measured.iter().sum())
    }

    /// When this layer last began waiting on the developer, if it is waiting now.
    ///
    /// **Not `in_state_since`, and the difference is a queue row's age.** That one answers
    /// for whatever state the layer is in, so a step reported `running` and never reported
    /// `waiting_on_you` would date the developer's wait from when the agent started. This
    /// asks the question the Inbox is asking: since when has this been mine to do?
    pub fn waiting_on_you_since(&self) -> Option<Timestamp> {
        self.runs
            .last()
            .filter(|run| run.is_open() && run.is_waiting_on_you())
            .and_then(|run| run.started_at)
    }

    /// When the layer entered the state it is in now, if a pass is still going.
    ///
    /// The queue's "waiting 20 min": how long the review has been in its present state.
    /// `None` once the layer is finished with, and `None` for a layer whose current pass
    /// has no recorded start.
    pub fn in_state_since(&self) -> Option<Timestamp> {
        self.runs
            .last()
            .filter(|run| run.is_open())
            .and_then(|run| run.started_at)
    }
}

/// One pass a layer has made: what it was doing, when that began, and what ended it.
///
/// **A pass is one continuous occupancy of one working state**, so a draft that was written,
/// sent back and written again is two passes at `running` with the developer's own wait
/// between them — which is what "a step that ran more than once" has to be able to count.
///
/// Both halves are optional, and each `None` says something different:
///
/// | Shape | What it means |
/// |---|---|
/// | start and finish | a pass that is over, and its length is known |
/// | start, no finish | the pass going on now |
/// | finish, no start | a layer that was finished before anything recorded a start — every finished layer of a review from before DEV-890 |
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewLayerRun {
    /// What the layer was doing: `running` for the agent's own work, `waiting_on_you` for
    /// the developer's turn. `None` when the start was never recorded, in which case
    /// nothing says which of the two it was.
    pub state: Option<ReviewLayerState>,
    pub started_at: Option<Timestamp>,
    /// The state the layer moved to, which is what ended the pass. `None` while the pass
    /// is still going.
    pub ended_as: Option<ReviewLayerState>,
    pub finished_at: Option<Timestamp>,
    /// The detail written against the state this pass was in — "waiting on you", or the
    /// developer's instruction back. `None` when none was written, or when the start was
    /// not recorded.
    pub detail: Option<String>,
}

impl ReviewLayerRun {
    /// How long this pass took, in whole seconds, or `None` when either end is missing.
    ///
    /// Never negative: a clock moved backwards between two writes would otherwise serve a
    /// duration that cannot have happened, and a zero there says "the record cannot tell"
    /// no less honestly than a negative number would say something false.
    pub fn seconds(&self) -> Option<i64> {
        match (self.started_at, self.finished_at) {
            (Some(from), Some(to)) => Some((to - from).max(0)),
            _ => None,
        }
    }

    /// Whether this is the pass going on now.
    pub fn is_open(&self) -> bool {
        self.finished_at.is_none()
    }

    /// Whether this pass was the developer being waited on.
    pub fn is_waiting_on_you(&self) -> bool {
        self.state == Some(ReviewLayerState::WaitingOnYou)
    }
}

/// How long a review has taken, as the four questions DEV-890 exists to answer.
///
/// **Every duration is whole seconds, and every one of them is nullable.** A figure the
/// record cannot answer is absent; it is never a nought, because a review from before
/// DEV-890 would then report that it took no time at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewTimings {
    pub review_id: i64,
    /// When the review was asked for: the review's own creation, which is the developer
    /// starting it or a session opening it.
    pub requested_at: Timestamp,
    /// When the draft was last ready for the developer — layer 6 entering
    /// `waiting_on_you`.
    ///
    /// The last time rather than the first: a draft sent back and redrafted is ready
    /// again, and the one that matters is the one the developer was last shown.
    pub draft_ready_at: Option<Timestamp>,
    /// When the developer signed the draft off.
    pub signed_off_at: Option<Timestamp>,
    /// When a session reported the review posted. A review with a time here is finished.
    pub posted_at: Option<Timestamp>,
    /// How long the review was with the agent: requested to draft ready, less the time
    /// spent waiting on the developer in between.
    ///
    /// `None` until the draft is ready — there is no end to measure to, and measuring to
    /// now would make a figure that grows while nothing happens.
    pub with_the_agent_seconds: Option<i64>,
    /// How long the review waited on the developer, over every layer and every pass:
    /// brief ready to confirmed, and draft ready to signed off.
    ///
    /// `None` when no wait has finished — which is not the same as a review nobody has
    /// been waiting on, and the screen says which.
    pub waiting_on_you_seconds: Option<i64>,
    /// When anything last wrote to this review. See [`Review::last_activity_at`].
    pub last_activity_at: Option<Timestamp>,
    /// All seven layers, in order, each with its passes and its total.
    pub layers: Vec<ReviewLayer>,
}

/// A review and the layer it is currently on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewAtLayer {
    pub review: Review,
    pub layer: ReviewLayer,
}

/// What the record holds of the author's response to a posted review.
///
/// Counts of recorded outcomes, so each one is a count of facts GitHub stated — never a
/// judgement about whether the author has engaged.
///
/// **Zero is only a measurement when something could have found one**, and that is a
/// different question for each of the three. A caller serving these to a screen has to
/// read `Review::harvested_at` and `PostedReview::findings_linked` and say which it is;
/// printing a nought over an unread thread is the one thing this project forbids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AuthorResponse {
    /// Replies **the pull request's author** wrote in a linked finding's thread.
    ///
    /// **The actor, not only the kind.** `review_desk_harvest`'s `actor_for` records a
    /// reply from any login that is not the pull request's author as
    /// [`Actor::Developer`], so counting `replied` rows alone credits the author with the
    /// developer's own replies. A reply the harvester could not attribute to the author
    /// is not counted here; the one review screen shows every outcome either way.
    pub replies: i64,
    /// Linked findings whose thread **the author** resolved.
    ///
    /// Counted by actor for the reason `replies` is, and it matters more here: on most
    /// repositories the author cannot resolve a review thread, so the reviewer usually
    /// does — and those resolutions are the developer's own.
    pub threads_resolved: i64,
    /// Findings whose code the harvester found changed after the commit the review read.
    ///
    /// **Not counted by actor, unlike the other two**: the harvester attributes this to
    /// nobody, because it is an observation about the code rather than an act by a person.
    ///
    /// **And distinct findings, counted once each.** The harvester keys this outcome on the
    /// commit it saw the change in — `code_changed:<sha>` — so a finding whose file is
    /// touched by three successive pushes gets three rows. Counting the rows would have
    /// drawn "6 findings with code changed since" on a review holding two, a figure that
    /// can exceed the findings it is about.
    ///
    /// **And not "commits since".** DEV-930 asks for that phrase and the record has no
    /// such figure: `round_commits` counts the commits *before* a round rather than after
    /// its posting, and this counts findings. Named as what it is.
    pub code_changed_after: i64,
}

/// A posted review whose pull request has not been merged or closed, and what has come
/// back on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostedReview {
    pub review: Review,
    /// When the review session reported it posted. `None` for a review whose GitHub
    /// review id was recorded by `review link` without a draft transition — it is posted,
    /// and nothing holds the time.
    pub posted_at: Option<Timestamp>,
    /// The GitHub review event it was posted as, chosen by the developer at approval.
    pub posted_as: Option<ReviewEvent>,
    /// How many findings the review holds.
    pub findings: i64,
    /// How many of them carry the id of the GitHub comment they were posted as.
    ///
    /// **This is what says whether a reply could have been seen at all.** The harvester
    /// reads a thread through a finding's `github_comment_id` and skips thread reading
    /// altogether when no finding has one — then marks the review harvested regardless.
    /// So zero here means there is nothing a reply could attach to, and zero replies is
    /// the absence of a measurement rather than one.
    pub findings_linked: i64,
    /// The counts, always. **Whether each one means anything is a question about its own
    /// source** — see [`AuthorResponse`], `Review::harvested_at` and `findings_linked`.
    pub response: AuthorResponse,
}

/// One of a review's seven steps, as a list needs it: where the review has got to.
///
/// **The four fields a row draws, and not the step's passes or its facts.** A
/// [`ReviewLayer`] carries both, and reading them costs two statements per step — which
/// for a list of every review on the record is a statement per review per step. Handing
/// back a `ReviewLayer` with its `runs` left empty would be worse than costly: an empty
/// `runs` means a step nothing has written, so a list would be claiming that of every
/// step it reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewStep {
    /// Which of the seven, from 1.
    pub number: i64,
    /// Fixed by the number, and derived from it rather than stored.
    pub name: ReviewLayerName,
    pub state: ReviewLayerState,
    /// The short phrase written against the state — "passed", "3 options", "waiting on
    /// you". `None` for a step that recorded none.
    pub detail: Option<String>,
}

/// A review and the step it has reached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewAtStep {
    pub review: Review,
    /// The highest round this pull request has reached, so a list can say "round 1 of 3".
    ///
    /// A bare round number in a column of its own reads as a count of rework against the
    /// author named two columns to its left. Said as one of a total, it is where this
    /// review sits in a sequence.
    pub rounds_on_pr: i64,
    /// The furthest step that is **not** `pending` — the highest-numbered one anything
    /// has moved off not-started.
    ///
    /// `None` when every step is pending, which is a review nothing has reported on at
    /// all. That is a different answer from step 1 pending, and the two are told apart
    /// here rather than by a screen reading a number: "nothing has started" and "the
    /// lint is pending" are different sentences.
    ///
    /// **Not "the furthest step anything has written".** [`Store::post_draft`] writes
    /// step 7 as `pending` the moment a review is posted, so that rule would report
    /// step 7 — the harvest — for a review whose harvest has not begun.
    pub step: Option<ReviewStep>,
    /// How this review left the desk, or `None` while it is in play.
    ///
    /// **Served rather than derived by the reader, because only one of the two is on the
    /// review.** A dismissal is `dismissed_at` and a page can see it; a finish is a fact
    /// about the pull request, read off whichever round of it a harvest last got to, and
    /// a page holding one row cannot compute that at all. DEV-957 asks for the two to be
    /// told apart everywhere a review is listed, and this is what a row reads to do it.
    pub left_the_desk: Option<LeftTheDesk>,
    /// Which way its pull request ended, for a finished review: merged or closed.
    ///
    /// **Read off the pull request and not off this round's own column**, which is the
    /// correctness of the whole field: three of the four rounds of Patrick's merged #2350
    /// have no `pr_state` of their own, so a row wording itself from `review.pr_state`
    /// would say "merged" about a pull request that closed, or say nothing. `None` for a
    /// review in play and for a dismissed one.
    pub finished_how: Option<PrState>,
    /// When its pull request merged or closed, for a finished review.
    ///
    /// `None` for a review in play, for a dismissed one, and for a finished one whose
    /// `pr_state_at` GitHub did not give — the draft page then says the pull request
    /// merged without naming the day rather than inventing one.
    pub finished_at: Option<Timestamp>,
}

/// What running the review-craft lint over a draft body reported.
///
/// Every field is optional, and `None` means the lint has not run rather than that it
/// found nothing: a count Review Desk cannot answer is absent, and zero is a
/// measurement.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftLint {
    /// Whether the lint reported no errors. Warnings do not fail it.
    #[serde(default)]
    pub passes: Option<bool>,
    #[serde(default)]
    pub visible_words: Option<i64>,
    /// The budget for this change's size, so a screen can say "118 of 150".
    #[serde(default)]
    pub word_budget: Option<i64>,
    #[serde(default)]
    pub findings_in_body: Option<i64>,
    /// Findings at disposition `in_draft`. A mismatch with `findings_in_body` means one
    /// was dropped silently.
    #[serde(default)]
    pub findings_expected: Option<i64>,
    /// Findings already raised in an earlier round on the same pull request. Non-zero
    /// is a review going in a circle.
    #[serde(default)]
    pub raised_before_on_pr: Option<i64>,
    /// The lint's error lines, verbatim, as the lint printed them. One string rather
    /// than a list, because the store holds what was reported and splitting it is a
    /// display decision.
    #[serde(default)]
    pub errors: Option<String>,
    #[serde(default)]
    pub checked_at: Option<Timestamp>,
}

impl DraftLint {
    /// Whether anything was reported at all.
    pub fn is_empty(&self) -> bool {
        *self == DraftLint::default()
    }
}

/// The draft review: one per review, replaced in place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub review_id: i64,
    /// The review body as GitHub-flavoured markdown, posted verbatim.
    pub body: String,
    pub status: DraftStatus,
    /// The GitHub review event chosen at approval. `None` until then.
    pub event: Option<ReviewEvent>,
    pub approved_at: Option<Timestamp>,
    /// Who approved it. Only the developer signs off.
    pub approved_by: Option<Actor>,
    /// The developer's instruction when the draft was returned.
    pub sent_back_note: Option<String>,
    pub sent_back_at: Option<Timestamp>,
    /// When the review session reported it posted. Set with the review's
    /// `github_review_id`, never by Review Desk acting on GitHub.
    pub posted_at: Option<Timestamp>,
    /// When a sign-off was withdrawn because the head moved under it, and the commit the
    /// developer had approved. Both `None` for a draft nobody has signed off, and both
    /// cleared when the developer approves again.
    ///
    /// **The draft is `drafting` when these are set.** The developer approved different
    /// code, so the next step is the session's — migration 18 carries the argument, and
    /// the page says why rather than leaving a draft that looks half-signed.
    ///
    /// **They survive the session's rewrite, and that is the decision.** Clearing them when
    /// a new body is written was the alternative, and it loses the sentence exactly when the
    /// developer comes back to look: the draft in front of them is a fresh one, their
    /// sign-off is gone, and nothing on the record would say why. So they are cleared by the
    /// next approval and by nothing else.
    pub signoff_withdrawn_at: Option<Timestamp>,
    pub signoff_withdrawn_head: Option<String>,
    pub lint: DraftLint,
    pub updated_at: Timestamp,
    /// How many times what posts has changed. Counted by the database — migration 24's
    /// triggers — so no writer can forget to. See [`DraftShown`].
    pub rev: i64,
    /// What the developer approved: the draft as it stood when the sign-off was written.
    ///
    /// `Some` while the draft is approved or posted, **except on a sign-off given before
    /// migration 24**, which recorded nothing it was of and reads `None`. SQLite has no
    /// SHA-256 to backfill it with. Such a sign-off is of no recorded draft, so a post should
    /// refuse it rather than guess. **From the page the way out is a send-back**: the API
    /// approves only a `ready` draft, so the developer sends it back, the session writes it
    /// ready again, and the developer approves what is then shown. (A repeat
    /// [`crate::Store::approve_draft`] records it too, for a caller of the store.)
    ///
    /// **This is what a post is held to** (DEV-1347): a draft whose
    /// [`crate::Store::draft_shown`] no longer equals this has changed since it was signed
    /// off, whatever its status says.
    pub approved_shown: Option<DraftShown>,
    /// Posted as a self-review that nobody signed off (DEV-2124). Then `approved_at` and
    /// `approved_by` are `None`, and the record itself refuses any event but a comment.
    pub self_review: bool,
}

/// What the developer was shown of a draft, as the sign-off endpoints receive it back.
///
/// **An act on a draft is an act on these three values, not on whatever the draft is when
/// the request lands** — DEV-1346. The page sends back the `shown` it was served with the
/// draft it rendered, and the store refuses the act, writing nothing, when any of the three
/// has moved since. Before this a session could rewrite the draft while the developer read
/// it, and the click approved text they never saw.
///
/// Three values rather than one, because each catches a different move. `body_sha256` is
/// the body as it posts. `threads_sha256` is the comments that post beside it, which are
/// composed from the findings as well as the blocks and so can change without the body
/// changing. `rev` is the compare-and-set, and it moves on any write of a block: a session's
/// `put_draft` rewrites every block, so it moves `rev` even when the words come out the same,
/// and the draft still counts as written under the developer. The body's own trigger counts
/// only a body that changed — migration 24.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftShown {
    /// SHA-256 of the body's UTF-8 bytes, lower-case hex.
    pub body_sha256: String,
    /// SHA-256 of the threads' JSON, lower-case hex. See [`crate::Store::draft_shown`].
    pub threads_sha256: String,
    /// The draft's revision. See [`Draft::rev`].
    pub draft_rev: i64,
}

/// A draft to store, replacing any draft already held for the review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewDraft {
    pub body: String,
    /// Either `drafting` or `ready`, and nothing else.
    ///
    /// **This is the boundary the sign-off decision rests on.** `approved` is reachable
    /// only through [`crate::Store::approve_draft`] and `posted` only through
    /// [`crate::Store::post_draft`], so whatever writes a draft cannot sign it off by
    /// writing a status.
    pub status: DraftStatus,
    /// What the lint said about this body, if it was run.
    pub lint: Option<DraftLint>,
    /// The blocks the body is composed of, in order, or `None` to write the body as one
    /// block of prose.
    ///
    /// **Given them, `body` is checked rather than stored**: the store composes the body
    /// from the blocks and refuses a `body` that differs by anything but trailing
    /// newlines, so a caller cannot leave the two saying different things. `None` is the
    /// honest way to write a draft nobody is going to decide on finding by finding — it
    /// stores one prose block holding the whole body, and the per-finding decisions then
    /// refuse, naming what is missing.
    #[serde(default)]
    pub sections: Option<Vec<NewDraftSection>>,
}

impl NewDraft {
    /// A finished draft: this body, waiting on the developer, written as one block.
    pub fn ready(body: impl Into<String>) -> Self {
        NewDraft {
            body: body.into(),
            status: DraftStatus::Ready,
            lint: None,
            sections: None,
        }
    }

    /// A draft part-written: this body, still the session's, written as one block.
    ///
    /// The counterpart of [`NewDraft::ready`], and what a session writes when it takes a
    /// ready draft back — which moves layer 6 off the developer, as `put_draft` says.
    pub fn drafting(body: impl Into<String>) -> Self {
        NewDraft {
            body: body.into(),
            status: DraftStatus::Drafting,
            lint: None,
            sections: None,
        }
    }

    /// A finished draft composed of these blocks, waiting on the developer.
    pub fn composed(sections: Vec<NewDraftSection>) -> Self {
        NewDraft {
            body: String::new(),
            status: DraftStatus::Ready,
            lint: None,
            sections: Some(sections),
        }
    }
}

string_enum! {
    /// What one block of a draft body is.
    ///
    /// Two kinds, and the division is the whole of DEV-877's composition: `finding` is the
    /// part a decision changes, and `prose` is everything else, carried through exactly as
    /// it was written. The summary sentence, the not-checked line, an index, a method
    /// line, a folded proof and a suppressed list are all prose — which is what lets the
    /// composed body reproduce what an agent wrote character for character.
    DraftSectionKind as "kind" {
        /// Markdown, posted verbatim. The store reads none of it.
        Prose => "prose",
        /// One finding: a heading the store composes, and the paragraph beneath it.
        Finding => "finding",
    }
}

/// One block of a draft body.
///
/// **A finding block's heading is composed and never stored**, from the finding's live
/// severity, its number and this title: `### Blocker · F1 · A retried delivery…`. That is
/// what makes "regrading changes the heading" a fact about the record rather than a second
/// copy of the severity that could disagree with the finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftSection {
    pub review_id: i64,
    /// Where it sits in the body, from 1. The store assigns it; no caller numbers blocks.
    pub position: i64,
    pub kind: DraftSectionKind,
    /// The finding this block is about, on a `finding` block and nowhere else.
    pub finding_seq: Option<i64>,
    /// The heading's title — the part after the severity and the number.
    pub title: Option<String>,
    /// The paragraph, as it will post. The developer's words once they have rewritten it.
    pub text: String,
    /// The title as the agent wrote it. Equal to `title` until the developer rewrites it.
    pub agent_title: Option<String>,
    /// The paragraph as the agent wrote it. **What a rewrite replaced**, kept so that the
    /// record can say what the developer changed and the feedback loop can learn from it.
    pub agent_text: String,
    /// The severity the heading is composed with, read from the finding. `None` on a prose
    /// block. Derived, never stored — regrading the finding changes it.
    pub severity: Option<Severity>,
    /// Whether this block is in the composed body.
    ///
    /// Derived, never stored: a prose block always posts, and a finding block posts while
    /// its finding is at disposition `in_draft` with an open round status. A cut finding's
    /// block stays on the record and stops being posted, which is the difference between
    /// a decision and a deletion.
    pub posted: bool,
}

impl DraftSection {
    /// Whether the developer has rewritten this block.
    ///
    /// Derived from the words rather than stored beside them, so it cannot disagree with
    /// them, and read through this function rather than compared at each caller so the
    /// rule — the title or the paragraph differs from the writer's own — lives in one
    /// place.
    pub fn rewritten(&self) -> bool {
        differs(
            (&self.title, &self.text),
            (&self.agent_title, &self.agent_text),
        )
    }
}

/// Whether a block's title or paragraph is not the writer's own: the rule behind
/// [`DraftSection::rewritten`], shared with the blocks a version keeps.
pub(crate) fn differs(
    (title, text): (&Option<String>, &String),
    (agent_title, agent_text): (&Option<String>, &String),
) -> bool {
    title != agent_title || text != agent_text
}

/// One inline thread the draft hands over, for the session to post on the code.
///
/// **Composed from the finding's block, and derived rather than stored.** The body is the
/// block's text inside the alert the severity picks; the place is the hunk's file and the
/// flagged line. Review Desk hands these over and posts nothing: the session puts them in
/// the `comments` array of the one `pulls/<n>/reviews` call, which is what keeps the review
/// count at one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftThread {
    /// The finding this thread is, by its number — the id the index row and the record
    /// share, and what `review-desk finding link` needs once GitHub has answered.
    pub finding_seq: i64,
    /// The same number as the key a person quotes: `F3`.
    ///
    /// **Served rather than built by the caller**, because it is also the string the
    /// comment's own marker carries, and two places that format it are two places it can
    /// drift. See [`DraftThread::body`].
    pub finding_key: String,
    /// The finding's live severity, which picked the alert.
    pub severity: Severity,
    /// The heading's title, as the index row carries it too.
    pub title: String,
    /// The file the comment is anchored on.
    ///
    /// **The hunk's file, not the finding's.** `line` is a line of the hunk, numbered from
    /// the hunk's own `start_line`, and a finding may point at one file and show the code of
    /// another.
    pub path: String,
    /// The line the comment sits on, in the new file's numbering.
    pub line: i64,
    /// The commit the path and the line above were measured on, or `None` for a finding
    /// written before the column existed.
    ///
    /// **Handed over because the session posting this comment is the one that can act on
    /// it.** GitHub anchors a review comment against the pull request's *current* head, so
    /// a thread whose line was measured on an earlier commit is a comment that may land on
    /// the wrong line — and the session reading this handover is the only thing in the
    /// loop that can re-read the diff. Review Desk states the fact and posts nothing; what
    /// to do about it is the session's, as every other thing in this handover is.
    pub line_sha: Option<String>,
    /// Which side of the diff, and it is always `RIGHT` — see [`FindingAnchor::SIDE`].
    pub side: String,
    /// The comment as it will post, GitHub-flavoured markdown.
    ///
    /// **It ends with `<!-- review-desk:F3 -->`, and that line is load-bearing.** GitHub's
    /// `pulls/<n>/reviews` call answers with the review and not with the comments it made,
    /// so a session has to read them back and match each one to its finding before
    /// `review-desk finding link` can be called — and the obvious key, the path and the
    /// line, is not unique: a Should and a Nit on the same line is ordinary, and pairing on
    /// it attaches the wrong comment to the wrong finding with nothing to show for it.
    /// Measured by the DEV-929 worker half. An HTML comment is invisible on GitHub and
    /// comes back verbatim in the comment's `body`, so the join is carried by the thing
    /// being joined.
    ///
    /// A session that signs its comments appends its `agent:` marker **after** this line.
    pub body: String,
}

/// Everything the review session needs to post the draft the developer signed off.
///
/// **One read, because posting is one call.** The house style puts each finding on the line
/// it concerns and the body is an index of them, and GitHub makes both in a single
/// `pulls/<n>/reviews` call — a thread added afterwards creates a second review, measured on
/// DEV-865's acceptance run. So the body and the threads are handed over together or the
/// session has to guess which it may post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftHandover {
    /// The review, for the repository, the pull request and the head commit to post at.
    pub review: Review,
    /// The draft, for the body to post and the event the developer chose.
    pub draft: Draft,
    /// The threads, most serious first. Empty when no finding can be anchored.
    pub threads: Vec<DraftThread>,
}

/// A block to write, in the order given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewDraftSection {
    pub kind: DraftSectionKind,
    #[serde(default)]
    pub finding_seq: Option<i64>,
    #[serde(default)]
    pub title: Option<String>,
    pub text: String,
}

impl NewDraftSection {
    /// A block of markdown, carried through as it is.
    pub fn prose(text: impl Into<String>) -> Self {
        NewDraftSection {
            kind: DraftSectionKind::Prose,
            finding_seq: None,
            title: None,
            text: text.into(),
        }
    }

    /// One finding's heading and paragraph.
    pub fn finding(seq: i64, title: impl Into<String>, text: impl Into<String>) -> Self {
        NewDraftSection {
            kind: DraftSectionKind::Finding,
            finding_seq: Some(seq),
            title: Some(title.into()),
            text: text.into(),
        }
    }
}

string_enum! {
    /// What the developer decided about one finding.
    ///
    /// **Eight decisions behind eleven buttons**, and the collapsing is deliberate: the
    /// designs label the same decision differently depending on where it is drawn, and two
    /// wire values for one act would be two things to keep in step for ever. "Keep" on a
    /// finding in the draft and "Post it" on a held-back nit both mean *this is posted*;
    /// "Cut" and "Drop" both mean *this is not*; "To a ticket" and "Move to a ticket" are
    /// one act on two screens.
    ///
    /// | Decision | The body | Disposition | Round status | Outcome |
    /// | -- | -- | -- | -- | -- |
    /// | `keep` | its block posts, written if it had none | `in_draft` | unchanged | `kept` |
    /// | `cut` | its block stops posting | `suppressed` | unchanged | `cut` |
    /// | `regrade` | its heading changes | unchanged | unchanged | `regraded` |
    /// | `rewrite` | its title and paragraph change | unchanged | unchanged | `rewritten` |
    /// | `to_ticket` | its block stops posting | `held_back` | `ticketed` | `ticketed` |
    /// | `raise_again` | its block posts | `in_draft` | `still_open` | `raised_again` |
    /// | `accept_reason` | its block stops posting | `suppressed` | `accepted` | `rejected` |
    /// | `withdraw` | its block stops posting | `suppressed` | `withdrawn` | `withdrawn` |
    ///
    /// Only the developer makes one, and the record says so twice: the outcome's actor is
    /// `developer` and a round status it changes is decided by `developer`.
    FindingDecision as "decision" {
        /// Post it as it stands. The designs' "Keep" and "Post it".
        Keep => "keep",
        /// Do not post it. It stays on the record, cut by the developer. The designs'
        /// "Cut" and "Drop".
        Cut => "cut",
        /// Post it at another severity.
        Regrade => "regrade",
        /// Post it in the developer's own words.
        Rewrite => "rewrite",
        /// Do not post it; it goes in the ticket for an agent. The designs' "To a ticket"
        /// and "Move to a ticket".
        ToTicket => "to_ticket",
        /// Say it again in this round. The reply the author's answer did not settle.
        RaiseAgain => "raise_again",
        /// The author's reason stands. The reason is required, and it is the outcome's
        /// detail — a rejection with no reason teaches the feedback loop nothing, and
        /// `RuleCounts::rejected_with_reason` counts only the ones that have one.
        AcceptReason => "accept_reason",
        /// It should not have been raised, or no longer holds.
        Withdraw => "withdraw",
    }
}

/// One decision on one finding, as the developer made it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub decision: FindingDecision,
    /// The severity to post it at. Required by `regrade` and refused by the rest, which
    /// would otherwise be able to change a severity without the record saying it was
    /// regraded.
    #[serde(default)]
    pub severity: Option<Severity>,
    /// The heading's new title, for a `rewrite`.
    #[serde(default)]
    pub title: Option<String>,
    /// The paragraph's new text, for a `rewrite`.
    #[serde(default)]
    pub text: Option<String>,
    /// Why, in the developer's words. The outcome's detail. Required by `accept_reason`
    /// and optional everywhere else: the design is one click, and the outcome's kind and
    /// actor are themselves the signal.
    #[serde(default)]
    pub note: Option<String>,
}

impl Decision {
    /// The plainest form of a decision: this one, with no further words.
    pub fn of(decision: FindingDecision) -> Self {
        Decision {
            decision,
            severity: None,
            title: None,
            text: None,
            note: None,
        }
    }
}

/// A decision, and everything it changed.
///
/// All three are read back inside the decision's own transaction, so the finding, the
/// draft and the outcome a caller is handed are the same instant of the record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionMade {
    pub finding: Finding,
    pub draft: Draft,
    pub outcome: Outcome,
}

/// The one ticket covering every nit held back from a review's draft.
///
/// The findings it covers are not stored against it. They are every finding on the
/// review at disposition `held_back`, read at the time of asking, so the set cannot
/// drift from the dispositions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NitTicket {
    pub review_id: i64,
    pub status: NitTicketStatus,
    /// The Linear ticket, opaque.
    pub ticket_id: Option<String>,
    /// The held-back findings the ticket covers, in sequence order.
    pub finding_seqs: Vec<i64>,
    pub requested_at: Option<Timestamp>,
    pub filed_at: Option<Timestamp>,
}

/// An accepted exception to a rule. The rule stays in force.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleException {
    pub id: i64,
    pub rule_id: i64,
    pub reason: String,
    pub created_at: Timestamp,
}

/// One repository, with what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSummary {
    /// The repository as `owner/repo`.
    pub repo: String,
    /// Reviews on this repository with no posted GitHub review yet.
    pub open_reviews: i64,
    /// Rules in force scoped to this repository.
    pub active_rules: i64,
}

/// A rule's counts.
///
/// Every field is optional because the set shown differs by stage, and because a count
/// Review Desk has no source for is absent rather than zero. The three fields that are
/// always `None` say so in their own documentation rather than being quietly dropped.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RuleCounts {
    /// Findings raised citing this rule.
    pub raised: Option<i64>,
    /// Of those, the ones with a `kept` outcome.
    pub kept: Option<i64>,
    /// Of those, the ones with a `rejected` outcome that gave a reason.
    pub rejected_with_reason: Option<i64>,
    /// Findings citing this rule other than the ones it came out of — the "cited by 6
    /// later findings" on the Rules screen.
    pub cited_by_findings: Option<i64>,
    /// Accepted exceptions.
    pub exceptions: Option<i64>,
    /// **Always `None`.** Catches by a lint or CI check. Review Desk holds no CI data
    /// and no filed issue gives it any.
    pub caught_by_check: Option<i64>,
    /// **Always `None`.** Findings raised by a review since the rule became a check.
    /// The same absent CI source.
    pub raised_in_a_review_since: Option<i64>,
    /// **Always `None`.** When a human reviewer last said this out loud. A GitHub
    /// harvest would own it; the harvester reads four kinds of outcome and this is not
    /// one of them.
    pub last_human_mention_at: Option<Timestamp>,
}

/// The figures across the top of the Rules screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesSummary {
    pub active_rules: i64,
    /// The per-repository cap. A rule set nobody can hold in their head is not a rule
    /// set.
    pub active_rules_cap: i64,
    /// **Always `None`.** The replay consistency check does not exist yet.
    pub replay_matched: Option<i64>,
    /// **Always `None`.** As above.
    pub replay_total: Option<i64>,
    /// Findings in the window with a `kept` outcome.
    pub findings_kept: Option<i64>,
    /// Findings created in the window.
    pub findings_total: Option<i64>,
    /// How many days those two figures cover.
    pub findings_window_days: Option<i64>,
    /// Pull requests where a finding was raised a second time — a review that went in
    /// a circle.
    pub raised_twice_on_one_pr: Option<i64>,
}

/// One thing a review needs an agent to do.
///
/// The review is carried whole rather than flattened, so the command line decides which
/// of its fields reach the wire and the store does not hold a second opinion about the
/// shape of its own records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkItem {
    pub kind: WorkKind,
    pub review: Review,
    /// How layer 2 was settled, or `None` while it is not.
    pub sign_off: Option<SignOff>,
    /// When the review entered this state: its creation for `review_requested`, the
    /// confirmation or the brief's write for `brief_settled`, and the draft's
    /// `sent_back_at` or `approved_at` for the other two.
    ///
    /// **`(kind, review.id, entered_at)` is the item's identity**, which is what a caller
    /// keyed on to avoid acting twice. It moves when a review re-enters a state: a draft
    /// sent back, revised and sent back again is `ready` in between, so the second
    /// send-back rewrites `sent_back_at` and the item is a new one.
    pub entered_at: Timestamp,
    /// The developer's instruction, on `draft_sent_back` and nothing else.
    pub note: Option<String>,
}

/// Which reviews a caller is asking about.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorkFilter {
    /// One review, for a session watching its own.
    pub review_id: Option<i64>,
    /// One repository, for a dispatcher that serves one.
    pub repo: Option<String>,
}

/// A rule that a finding names, which is kept in one of two places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamedRule {
    /// One kept in this record, by its number.
    Here(i64),
    /// One in the rulebook, by its key.
    InTheRulebook(String),
}

/// What to look for among the findings of all reviews.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FindingSearch {
    /// Words that all have to be in the title or the claim. A part of a word counts.
    pub words: Option<String>,
    /// Only reviews of this repository.
    pub repo: Option<String>,
    /// Only findings that name this rule.
    pub rule: Option<NamedRule>,
}

/// A finding with the pull request it is on, which the finding itself does not say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundFinding {
    pub repo: String,
    pub pr: i64,
    pub round: i64,
    /// Without its hunk, fix references and evidence ids, which a list does not show.
    pub finding: Finding,
}

/// What a search found, and how much it looked through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundFindings {
    pub findings: Vec<FoundFinding>,
    /// Every review in the searched repositories, also those without a finding. It is what makes
    /// an empty answer readable: nothing in 300 reviews, or no review to look in.
    pub reviews_searched: i64,
}

/// How many rules one repository may hold in force before the set stops being one
/// anybody can remember.
pub const ACTIVE_RULES_CAP: i64 = 20;

// ---------------------------------------------------------------------------------------
// A finding's identity across rounds, and what changed between them. DEV-873.
//
// Appended rather than slotted in beside the sets above, deliberately: three sessions are
// editing this file at once, and an append conflicts with nothing.
// ---------------------------------------------------------------------------------------

string_enum! {
    /// What became of a finding **in one round**.
    ///
    /// **Not the same set as [`Disposition`], and the two answer different questions.** A
    /// disposition says what is to become of the finding in this round's draft; this says
    /// what happened to the finding itself. A fixed finding has nothing to post, so it is
    /// `fixed` here and absent from the draft — which a disposition could not express
    /// without `suppressed` coming to mean two different things.
    ///
    /// Nothing derives one of these. DEV-873 puts deciding the status out of scope on
    /// purpose: an agent or the developer sets it, and says how they checked.
    RoundStatus as "round_status" {
        /// Raised in this round. Every finding starts here, including every finding
        /// written before migration 7.
        New => "new",
        /// The author fixed it, and somebody checked that they had.
        Fixed => "fixed",
        /// Still there. This is the status that makes a round go in a circle, and
        /// [`RoundStatus::is_open`] is what counts the rounds it has stayed in.
        StillOpen => "still_open",
        /// The author gave a reason and it was accepted. The reason is the checked note.
        Accepted => "accepted",
        /// Withdrawn by the reviewer: it should not have been raised, or no longer holds.
        Withdrawn => "withdrawn",
        /// Moved to a ticket, and so not part of this round.
        Ticketed => "ticketed",
    }
}

impl RoundStatus {
    /// Whether the finding is still outstanding at this status.
    ///
    /// `new` and `still_open` only. The other four are settled one way or another, which
    /// is what "2 fixed · 2 still open · 1 new" counts and what stops the consecutive-round
    /// count carrying on past the round a finding was answered in.
    pub fn is_open(&self) -> bool {
        matches!(self, RoundStatus::New | RoundStatus::StillOpen)
    }
}

string_enum! {
    /// Who decided a finding's status in a round.
    ///
    /// **Deliberately not [`Actor`].** `Actor` is who brought an *outcome* about —
    /// developer, author or harvester — and it is on the wire in `Outcome`, so widening it
    /// would change a published shape. More to the point it has no value for an agent, and
    /// an agent decides most of these: recording that as `developer` would put the
    /// developer's name against a check nobody showed them, which is exactly what
    /// [`SignOff::Waived`] was added to stop.
    ///
    /// **This is not a sign-off.** Only the developer signs off, in the dashboard. Saying
    /// a finding is fixed is not approving a review, and `agent` is here so that the record
    /// can tell the two apart.
    DecidedBy as "round_status_by" {
        /// The developer, in the dashboard.
        Developer => "developer",
        /// A review session.
        Agent => "agent",
        /// The pull request's author, through a reply the harvester read.
        Author => "author",
    }
}

/// A finding's status in a round, with who decided it and how.
///
/// One shape for carrying a finding forward and for changing the status of one already
/// carried, because they record the same four facts. A second type would be the first with
/// the same fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindingCarry {
    pub status: RoundStatus,
    /// Who decided. Required: "each change records who decided" is the whole point, and a
    /// default would make it the record's guess rather than the caller's statement.
    pub by: DecidedBy,
    /// How it was checked, in the checker's own words.
    #[serde(default)]
    pub checked: Option<String>,
    /// The commit the status rests on — for a fixed finding, the commit that fixed it.
    #[serde(default)]
    pub commit: Option<String>,
}

/// The previous round's findings, ready to be carried into this one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Carryable {
    /// The review of the previous round.
    pub from_review_id: i64,
    pub from_round: i64,
    /// Every finding that round held, in number order — settled ones included.
    ///
    /// Settled ones are not filtered out. A finding ticketed in round 1 is not part of
    /// round 2, and the page says so in those words; deciding that here would hide from
    /// the caller the one fact it needs to say it.
    pub findings: Vec<Finding>,
}

/// One commit between two rounds' head commits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoundCommit {
    pub review_id: i64,
    /// The commit, as GitHub gave it. Never parsed.
    pub sha: String,
    /// Where GitHub listed it, from 0, oldest first.
    pub position: i64,
    /// The commit message's first line.
    pub summary: String,
    pub committed_at: Option<Timestamp>,
    /// The files it touched, in path order.
    pub files: Vec<String>,
}

/// A commit to record against a round.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewRoundCommit {
    pub sha: String,
    pub summary: String,
    #[serde(default)]
    pub committed_at: Option<Timestamp>,
    #[serde(default)]
    pub files: Vec<String>,
}

/// How a round's findings stand, by status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RoundStatusCounts {
    pub new: i64,
    pub fixed: i64,
    pub still_open: i64,
    pub accepted: i64,
    pub withdrawn: i64,
    pub ticketed: i64,
}

impl RoundStatusCounts {
    /// Count one finding's status.
    pub fn add(&mut self, status: RoundStatus) {
        let field = match status {
            RoundStatus::New => &mut self.new,
            RoundStatus::Fixed => &mut self.fixed,
            RoundStatus::StillOpen => &mut self.still_open,
            RoundStatus::Accepted => &mut self.accepted,
            RoundStatus::Withdrawn => &mut self.withdrawn,
            RoundStatus::Ticketed => &mut self.ticketed,
        };
        *field += 1;
    }
}

/// One round of a pull request, as the timeline across the top of the page reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoundSummary {
    pub review_id: i64,
    pub round: i64,
    pub head_sha: String,
    pub created_at: Timestamp,
    /// Whether the developer has dismissed this round.
    ///
    /// **DEV-954: the timeline was drawing a dismissed round as live.** Everything else
    /// here is a count, and a round with two findings and a posted draft looks exactly like
    /// a round the developer took out of play — so the one fact that changes what every
    /// other field means was the one the wire did not carry. The timeline draws it struck
    /// through and says the word.
    pub dismissed: bool,
    /// When this round's draft was posted. `None` for a round that has not been.
    pub posted_at: Option<Timestamp>,
    /// The GitHub review event it was posted as, or is to be posted as.
    pub event: Option<ReviewEvent>,
    pub findings: i64,
    /// Commits recorded between the previous round's head and this one's.
    pub commits: i64,
    /// Replies the harvester read on this round's findings.
    pub replies: i64,
    pub threads_resolved: i64,
    pub statuses: RoundStatusCounts,
    /// Whether a brief was written **for this round**.
    ///
    /// A round holds its own brief or holds none: `briefs` is keyed by `review_id`, as is
    /// every record behind steps 1 to 4, and opening a round copies none of it. So this is
    /// how a step page can say which round wrote the understanding it is pointing at,
    /// rather than guessing the first — which is wrong the moment a later round rewrites
    /// the brief.
    pub brief_written: bool,
}

string_enum! {
    /// What a row of `round_head_updates` records.
    ///
    /// **The kind names the event, not a property of the diff**, and migration 18 carries
    /// the argument: a `diff_changed` boolean would hold false for every move nobody said
    /// anything about, which is an assertion the record was never given.
    HeadUpdateKind as "kind" {
        /// New commits on an unposted round: the round's head became `to_sha`.
        Moved => "moved",
        /// The caller said the pull request's own diff against its base is unchanged, so
        /// the commits only brought the base branch in. The head stayed at `from_sha` and
        /// nothing else changed.
        BaseOnly => "base_only",
        /// The duplicate-round tidy folded an earlier unposted round into this one.
        /// `from_sha` is the folded round's head.
        Folded => "folded",
    }
}

/// One thing that happened to a round's head commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadUpdate {
    pub id: i64,
    pub review_id: i64,
    pub kind: HeadUpdateKind,
    /// The commit the round was of. For a `folded` row, the folded round's head.
    pub from_sha: String,
    /// The commit reported. The round's head for a `moved` row, and a commit the round
    /// never became for the other two.
    pub to_sha: String,
    pub at: Timestamp,
}

/// Everything that has happened to one round's head, with the counts a page reads.
///
/// **This is the sentence "Updated for 3 commits since `8e1b6d3`" and the evidence under
/// it.** DEV-962 asks the review page to say that and the code review to show what changed
/// since the draft was written, so the rows come with the answer rather than the page
/// deriving one and the API another.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HeadUpdates {
    /// The commit this round was opened on: the first move's `from_sha`. `None` for a round
    /// whose head has never moved — which is every round before DEV-962 and every round
    /// the author has not pushed to.
    pub since_sha: Option<String>,
    /// How many times the head moved.
    pub moved: i64,
    /// How many times commits arrived that only brought the base branch in.
    pub base_only: i64,
    /// How many earlier unposted rounds the tidy folded into this one.
    pub folded: i64,
    /// How many of this round's recorded commits came after `since_sha`.
    ///
    /// **Three-valued, and the null is the honest half.** It is counted from
    /// `round_commits`, which a session writes when it reads the pull request — so a round
    /// whose commits were never recorded, or recorded before the head moved and not since,
    /// cannot answer "3 commits" and must not answer "0 commits". The page then says it was
    /// updated since a commit without counting them.
    pub commits: Option<i64>,
    /// When the last of them happened. `None` when there have been none.
    pub last_at: Option<Timestamp>,
    /// Every one of them, oldest first.
    pub updates: Vec<HeadUpdate>,
}

string_enum! {
    /// What the duplicate-round tidy would do with one extra unposted round.
    ///
    /// **Two acts, because two kinds of row are on the record.** DEV-962: the tidy "folds
    /// them into the newest (or dismisses them); nothing is deleted without confirmation".
    /// Which one a round gets is [`ReviewWork::started`]'s question, and nothing else:
    /// holding a brief, a finding, a draft or a posted review is work a delete would lose.
    TidyAct as "act" {
        /// It holds nothing a delete would lose, so its head is recorded on the newest
        /// round and the empty row goes.
        Fold => "fold",
        /// It holds work, so it is kept and hidden instead — which is what a dismissal is
        /// for, and the developer's reason goes on it.
        Dismiss => "dismiss",
    }
}

/// A round, named by the three things that identify it on a screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoundRef {
    pub review_id: i64,
    pub round: i64,
    pub head_sha: String,
}

/// One extra unposted round, with what it holds and what the tidy would do with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraRound {
    pub review_id: i64,
    pub round: i64,
    pub head_sha: String,
    pub created_at: Timestamp,
    /// What it holds, in the words a refused delete is composed from: "a brief and 4
    /// findings", or "nothing". **The screen says this before the developer agrees to
    /// anything** — it is the sentence that makes a dismissal the obvious choice over a
    /// fold, and the tidy is not allowed to ask for a decision without it.
    pub holds: String,
    pub act: TidyAct,
}

/// One pull request's extra unposted rounds, and the round they would fold into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateRounds {
    pub repo: String,
    pub pr: i64,
    /// The pull request's title, from whichever of its rounds holds one.
    pub title: Option<String>,
    /// The newest round: the one that can still post, and the one the others fold into.
    pub newest: RoundRef,
    /// The extra rounds, oldest first. Never empty — a pull request with none is not in
    /// the answer at all.
    pub extras: Vec<ExtraRound>,
}

/// A folded round: the row that went, and the round its head was recorded on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldedRound {
    /// The round that was folded away. Nothing can read it again, and a screen has a line
    /// to draw about what went.
    pub folded: Review,
    /// The newest round, which now carries the folded round's head as an update.
    pub into: Review,
}

/// A finding with the three things about it that are derived from the carry chain rather
/// than stored.
///
/// Derived, so none of them can drift. The chain and the round's commits are the source,
/// and both are written by something else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingInRound {
    pub finding: Finding,
    /// Which round it was carried from, by number. `None` when it was raised in this one.
    pub continues_round: Option<i64>,
    /// How many consecutive rounds it has been open, counting this one. 0 when it is not
    /// open now — "open for 2 rounds" is a sentence about a finding that still is.
    pub rounds_open: i64,
    /// Whether this is a new finding on code that has not changed since the previous
    /// round — a thing the earlier round could have caught and did not.
    ///
    /// `None` when the question cannot be answered: a first round, a finding that is not
    /// new, a finding that names no file, or a round whose commits have not been recorded.
    /// Three-valued on purpose — reporting `false` for "nobody looked" would read as "this
    /// was not missed".
    pub late: Option<bool>,
}

/// A review GitHub has asked for, as the record holds it.
///
/// **The one record here that is not about a review.** DEV-996: the Locus dispatcher sees a
/// GitHub review request before any session opens a round, and until it did the pull
/// request was on GitHub, in the dispatcher's backlog and nowhere on the queue. So this is
/// keyed on the pull request and holds no review id.
///
/// **Whether it has been answered is not here.** `Store::review_request_satisfied_by` is
/// the comparison — a round of this pull request opened at or after `requested_at` — and it
/// is made every time the question is asked rather than written down. Migration 21 carries
/// why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewRequest {
    /// The repository as `owner/repo`, in the form the record keys on.
    pub repo: String,
    pub pr: i64,
    /// When GitHub asked, as the caller watching GitHub reports it. Not when Review Desk
    /// was told: the dispatcher can be minutes or hours behind, and "requested 3 days ago"
    /// is a sentence about the request rather than about the dispatcher.
    pub requested_at: Timestamp,
    /// When the request was withdrawn, or `None` for an open one.
    pub withdrawn_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl ReviewRequest {
    /// Whether GitHub has taken this request away.
    pub fn is_withdrawn(&self) -> bool {
        self.withdrawn_at.is_some()
    }
}

string_enum! {
    /// Who wrote a message on a review.
    MessageAuthor as "author" {
        /// The developer, from the dashboard. The only way a developer's message is written.
        Developer => "developer",
        /// The review's session, through `review-desk message reply`.
        Session => "session",
    }
}

string_enum! {
    /// What a message is.
    ///
    /// **None of these signs anything off.** A message can ask for an explanation or for
    /// rework; approving, confirming and posting are not messages and never will be.
    MessageKind as "kind" {
        /// The developer asks the session something.
        Ask => "ask",
        /// The developer sent the draft back; the note is this message's body.
        SendBack => "send_back",
        /// The session answers.
        Reply => "reply",
    }
}

/// One message on a review, from the developer or the review's session. Migration 22.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewMessage {
    pub review_id: i64,
    /// The message's number on this review, from 1.
    pub seq: i64,
    /// The step of the review it was written on.
    pub step: ReviewLayerName,
    pub author: MessageAuthor,
    pub kind: MessageKind,
    pub body: String,
    /// The `seq` of the message this answers, when a reply names one.
    pub in_reply_to: Option<i64>,
    pub created_at: Timestamp,
    /// When something delivered it to a session, or `None` while nothing has.
    pub read_at: Option<Timestamp>,
    /// The session that read it, as the deliverer named it.
    pub read_by_session: Option<String>,
    /// When Review Desk last asked Allele to hand this question to the review's session and
    /// Allele did not say it had failed — `prompted`, or an answer that leaves it uncertain —
    /// or `None` while it never has. Only an `ask` is ever handed over. Migration 29, DEV-1383.
    pub handed_over_at: Option<Timestamp>,
    /// How many times it has been handed over, counted as `handed_over_at` is. At most [`crate::HANDOVER_AT_MOST`].
    /// Migration 29.
    pub handed_over_count: i64,
    /// Where it sits on the page: a tab, and a finding when it is about one. Migration 26.
    pub about: crate::answer::About,
    /// The reply as the answer contract parsed it, or `None` for a reply written as prose,
    /// every developer's message, and everything written before migration 26. `body` is
    /// the raw text either way. Migration 26.
    pub answer: Option<crate::answer::Answer>,
    /// **A later reply that replaces this one**, worked out when the conversation is read
    /// rather than stored: a `working` reply is superseded by the next parsed reply to the
    /// same question, and a `cant` by the next parsed `answer` to it. Nothing else is.
    pub superseded_by: Option<i64>,
    /// `false` on a message from a Mac that might not sign off when it was sent, and otherwise
    /// left out. **Such a message is no approval, whatever its words are.** Migration 38.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<bool>,
    /// That Mac's name. There exactly when `approval` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac_name: Option<String>,
}

impl ReviewMessage {
    /// Whether the reply parsed as the answer contract. Only a parsed reply is drawn as an
    /// answer, offers actions or is counted.
    pub fn parsed(&self) -> bool {
        self.answer.is_some()
    }
}

/// The developer's request for a fresh session on a review. Migration 23.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreshSessionRequest {
    pub review_id: i64,
    pub requested_at: Timestamp,
    /// When a dispatcher looked and did not start one, or `None` while it is waiting.
    pub declined_at: Option<Timestamp>,
    /// Why not, in the dispatcher's words.
    pub declined_reason: Option<String>,
}

string_enum! {
    /// Whose word a post through Review Desk rests on — DEV-1347.
    ///
    /// **It always falls toward the weaker label.** `typed` is only ever written when Allele
    /// itself confirms that the developer typed the go-ahead into that session; anything
    /// short of that — no Allele, an Allele without the check, a check that did not answer,
    /// an answer that was not an unqualified yes — is `desk`.
    PostBasis as "basis" {
        /// Allele saw the developer type the go-ahead in the session that posted.
        Typed => "typed",
        /// Posted through Review Desk after the dashboard sign-off; nobody checked who said
        /// go ahead.
        Desk => "desk",
        /// A review of the user's own pull request, posted as a comment without a sign-off
        /// (DEV-2124). Only the store writes it, on a draft that nobody approved.
        SelfReview => "self",
    }
}

string_enum! {
    /// Where one attempt to post a review through Review Desk got to.
    PostedTagStatus as "posted_tag_status" {
        /// Recorded and not yet answered by GitHub — or answered in a way that cannot say
        /// whether the review went up. A second post is refused while one exists.
        Pending => "pending",
        /// GitHub accepted it, and `github_review_id` is the review it became.
        Posted => "posted",
        /// GitHub refused, or could not be reached. Nothing went up, and it may be retried.
        Failed => "failed",
    }
}

/// One attempt to post a review through Review Desk, and the tag it carried — DEV-1347.
///
/// **The salt is not here.** It never leaves the `posted_tags` table: a reader that has it
/// can recompute every HMAC in the tag, so nothing that prints a record carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostedTag {
    pub id: i64,
    pub review_id: i64,
    pub github_review_id: Option<String>,
    pub status: PostedTagStatus,
    /// The approval statement, `review-desk/approval@1`, as the JCS bytes the HMAC was
    /// taken over.
    pub statement: String,
    pub statement_hmac: String,
    pub line_hmac: Option<String>,
    /// The go-ahead line, as the developer typed it. Kept here and never posted.
    pub go_ahead_line: Option<String>,
    pub go_ahead_at: Option<Timestamp>,
    pub session_id: String,
    pub basis: PostBasis,
    pub install_id: String,
    pub created_at: Timestamp,
    pub posted_at: Option<Timestamp>,
    pub failure: Option<String>,
}

/// What a review on GitHub says about how it was posted, read against this Mac's record.
///
/// The four rows DEV-1347 names, plus the one it implies: a tag this build will not read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reading", rename_all = "snake_case")]
pub enum TagReading {
    /// A tag whose statement this record holds, keyed with the salt it holds.
    Held { basis: PostBasis, review_id: i64 },
    /// A well-formed tag whose statement this Mac's record does not hold.
    NotHeld,
    /// No tag at all.
    NoTag,
    /// Something that claims to be a tag and is not one this grammar accepts.
    Rejected { reason: String },
}

impl TagReading {
    /// The sentence the developer reads under a posted review.
    pub fn sentence(&self) -> &'static str {
        match self {
            TagReading::Held {
                basis: PostBasis::Typed,
                ..
            } => {
                "Posted through Review Desk after you said go ahead in the session (Allele saw \
                 it typed)"
            }
            TagReading::Held {
                basis: PostBasis::Desk,
                ..
            } => "Posted through Review Desk; nobody checked who said go ahead",
            TagReading::Held {
                basis: PostBasis::SelfReview,
                ..
            } => "Posted through Review Desk as a self-review, without a sign-off",
            TagReading::NotHeld => {
                "Says it went through Review Desk, but this Mac has no record of it"
            }
            TagReading::NoTag => "Posted without going through Review Desk",
            TagReading::Rejected { .. } => {
                "Carries a tag Review Desk did not write, so it says nothing about how it was \
                 posted"
            }
        }
    }
}

/// **Which message prompted a developer's act**, and which of its suggestions — DEV-1334.
///
/// `message` is the reply's number on the review. `suggestion` is the suggestion's place in
/// that reply's `suggests`, from 1, or `None` when the developer turned the whole answer into
/// a finding rather than accepting one thing it suggested.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptedBy {
    pub message: i64,
    #[serde(default)]
    pub suggestion: Option<i64>,
}

string_enum! {
    /// What the developer made of one suggestion.
    SuggestionVerdict as "verdict" {
        /// Taken: the decision it suggested is in the record, through the page's own call.
        Accepted => "accepted",
        /// Not taken, with the developer's reason when they gave one.
        Dismissed => "dismissed",
    }
}

/// The developer's answer to one suggestion, or to a whole answer turned into a finding.
/// Migration 27.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestionAnswer {
    pub review_id: i64,
    /// The reply the suggestion is in.
    pub message: i64,
    /// Its place in the reply's `suggests`, from 1, or `None` for the whole answer.
    pub suggestion: Option<i64>,
    pub verdict: SuggestionVerdict,
    /// Why it was dismissed, in the developer's words. Only ever on a dismissal.
    pub reason: Option<String>,
    /// The finding an acceptance added, when it added one.
    pub finding_seq: Option<i64>,
    /// The outcome an acceptance recorded, when it was a decision on a finding.
    pub outcome_id: Option<i64>,
    pub answered_at: Timestamp,
}

/// A finding the developer adds from the conversation: what `new_finding` carries, and what
/// *Turn into a finding* asks for. DEV-1334.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeveloperFinding {
    pub severity: Severity,
    pub title: String,
    /// Where it is, as the session would cite it: `path/to/file.php:41`, or a phrase.
    #[serde(rename = "where")]
    pub at: String,
    pub basis: crate::answer::Basis,
}
