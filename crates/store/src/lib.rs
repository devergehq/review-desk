//! The Review Desk record store.
//!
//! **This crate is the only code that opens the database file.** The binary, and every
//! later caller — the local HTTP API, the dashboard, the harvester — goes through the
//! typed functions here. That is the project's first rule of interaction: one way in.
//!
//! ```no_run
//! use review_desk_store::{NewReview, Store};
//!
//! let store = Store::open("/tmp/review-desk.db")?;
//! let review = store.create_review(NewReview {
//!     repo: "devergehq/review-desk".to_string(),
//!     pr: 1,
//!     head_sha: "c0ffee".to_string(),
//!     round: 1,
//!     ..Default::default()
//! })?;
//! println!("review {}", review.id);
//! # Ok::<(), review_desk_store::StoreError>(())
//! ```

#![deny(missing_debug_implementations)]

pub mod answer;
mod caller;
pub mod clock;
mod entities;
pub mod error;
pub mod evidence;
pub mod migrations;
pub mod model;
pub mod normalise;
pub mod path;
mod safe_mode;
pub mod tag;
mod this_mac;
mod write;

use std::path::{Path, PathBuf};

use rusqlite::Connection;

pub use crate::answer::{
    About, Accepting, Answer, AnswerAbout, AnswerKind, Basis, FindingNumber, Point, ReplyCall,
    ReviewTab, Suggestion, SuggestionType,
};
pub use crate::caller::{Caller, CallingMac, CALLER_ENV_VAR, CALLER_HEADER};
pub use crate::clock::Clock;
pub use crate::entities::brief_structure::{
    BlindPassState, BriefBlindPass, BriefDisagreement, BriefFlowBox, BriefFlowRow, BriefOpenChoice,
    BriefOptionVerdict, BriefPart, BriefPartFile, BriefProblem, BriefSupportTable, FlowSide,
    OptionProposer, ProblemStatement, ProblemVerdict, WhatIsWrong, MOST_BOXES_IN_A_FLOW_ROW,
};
pub use crate::entities::composition::finding_heading;
pub use crate::entities::decision::{TicketedAndApproved, DEVELOPER_DECISIONS};
pub use crate::entities::evidence_run::{
    ChangedFiles, EvidenceDecision, EvidenceFile, EvidenceFileState, EvidenceFiles, EvidenceRun,
    EvidenceScope, GatherOutcome, GatheredRun, NewEvidenceRun, ReviewEvidence,
};
pub use crate::entities::house_style::thread_marker;
pub use crate::entities::mac::SessionOn;
pub use crate::entities::message::{Handover, HANDOVER_AGAIN_AFTER_SECS, HANDOVER_AT_MOST};
pub use crate::entities::notice::{Notice, NoticeEnd};
pub use crate::entities::posted::{same_commit, PendingPost, PostRequest};
pub use crate::entities::pr_assets::{PostedShot, PrAssetsFolder, PR_ASSETS_BRANCH};
pub use crate::entities::provenance::{
    AcceptanceCriterion, CriterionStatus, DescriptionLintResult, DescriptionLintStatus, FileChange,
    FileCheck, NewAcceptanceCriterion, NewDescriptionLintResult, NewFileChange, NewReviewSource,
    ReviewProvenance, ReviewSource, SourceKind,
};
pub use crate::entities::session::SessionReply;
pub use crate::entities::shown::{brief_hash, sha256_hex, shown_of};
pub use crate::entities::versions::{
    ChangedSince, DraftEdit, DraftHistory, DraftStory, DraftVersion, FindingChange, KeptSection,
    WrittenDraft,
};
pub use crate::error::{Result, StoreError};
pub use crate::migrations::newest_version;
pub use crate::model::{
    now, Actor, AuthorResponse, Brief, BriefOption, Carryable, DecidedBy, Decision, DecisionMade,
    DeveloperFinding, DiffAtHead, Disposition, Draft, DraftHandover, DraftLint, DraftSection,
    DraftSectionKind, DraftShown, DraftStatus, DraftThread, DraftWriter, DuplicateRounds,
    ExtraRound, Finding, FindingAnchor, FindingCarry, FindingDecision, FindingHunk, FindingInRound,
    FindingRef, FindingSearch, FoldedRound, FoundFinding, FoundFindings, FreshSessionRequest,
    FullReview, HeadUpdate, HeadUpdateKind, HeadUpdates, HunkLine, HunkLineMarker, LayerFact,
    LeftTheDesk, MessageAuthor, MessageKind, NamedRule, NewBrief, NewDraft, NewDraftSection,
    NewFinding, NewLayerFact, NewOutcome, NewReview, NewRoundCommit, NewRule, NitTicket,
    NitTicketStatus, NotForSigning, OpenedAction, OpenedReview, OutOfPlay, Outcome, OutcomeKind,
    PostBasis, PostedReview, PostedTag, PostedTagStatus, PrState, PromptedBy, RepoSummary, Review,
    ReviewAtLayer, ReviewAtStep, ReviewEvent, ReviewFacts, ReviewLayer, ReviewLayerName,
    ReviewLayerRun, ReviewLayerState, ReviewLinks, ReviewMessage, ReviewRequest, ReviewStep,
    ReviewTimings, ReviewWork, ReviewsShown, RoundCommit, RoundRef, RoundStatus, RoundStatusCounts,
    RoundSummary, Rule, RuleCounts, RuleException, RuleScope, RuleStage, RulesSummary, Severity,
    SignOff, SuggestionAnswer, SuggestionVerdict, TagReading, TakeOutcome, Taken, TakenReview,
    TidyAct, Timestamp, Verification, WorkFilter, WorkItem, WorkKind, ACTIVE_RULES_CAP,
};
/// Whether a string is a repository name — the one copy of that rule. See
/// [`normalise::is_repo_name`].
pub use crate::normalise::is_repo_name;
pub use crate::path::{default_db_path, is_store_of, resolve_db_path, DB_ENV_VAR};
pub use crate::safe_mode::{safe_mode, SAFE_MODE_ENV_VAR};
pub use crate::this_mac::{is_mac_id, this_mac, users_home, MacFile, MacName};

/// A repository name as the record spells it: trimmed and lower-cased.
///
/// **Exported so a surface outside this crate can say the stored form.** Every lookup
/// keys on this, and `review find` has to be able to name the repository it searched
/// rather than the argument it was handed — a repository spelled two ways is one
/// repository, and an answer repeating the caller's own spelling is how that stopped
/// being visible when a lookup missed.
pub fn normalised_repo(given: &str) -> String {
    normalise::repo(given)
}

/// An open Review Desk database, migrated to a known schema version.
#[derive(Debug)]
pub struct Store {
    conn: Connection,
    path: PathBuf,
    /// Which file that was when it was opened.
    file: Option<path::FileId>,
    clock: Clock,
}

impl Store {
    /// Open the database at `path`, creating it if it is not there, and apply every
    /// pending migration.
    ///
    /// A missing parent directory is created. A database newer than this build knows
    /// about is refused rather than guessed at.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_at_version(path, migrations::newest_version())
    }

    /// Open the database at `path`, stamping every write from `clock`.
    ///
    /// **The store stamps the clock, and this is where the stamp comes from** — DEV-890.
    /// Nothing a caller passes to a write function carries a time, so a duration cannot
    /// be backdated or invented; a test that needs to measure one opens the store with a
    /// clock it can move. See [`crate::clock`] for why that is a constructor rather than
    /// an argument on every write, and why the clock a test moves cannot be built in a
    /// release binary.
    pub fn open_with_clock(path: impl AsRef<Path>, clock: Clock) -> Result<Self> {
        let store = Self::open(path)?;
        Ok(Store { clock, ..store })
    }

    /// Open the database the environment points at: `REVIEW_DESK_DB` if set, else
    /// `~/.review-desk/review-desk.db`.
    ///
    /// **The door of every command and agent tool**, so what holds for each of them is here:
    /// nothing is opened for a caller that cannot be read or on a Mac whose records are
    /// elsewhere, and the calling Mac is noted whatever the call is for.
    pub fn open_default() -> Result<Self> {
        let caller = Caller::of_this_command(None)?;
        let store = Self::open_for_pages()?;
        store.note_mac(&caller)?;
        Ok(store)
    }

    /// The same database for a page server, which notes a Mac only once it may write: see
    /// [`Store::note_mac`].
    pub fn open_for_pages() -> Result<Self> {
        this_mac()?;
        Self::open(resolve_db_path()?)
    }

    /// Open the database and migrate only as far as `target`.
    ///
    /// This exists so that a test, or a recovery, can hold a database at an older
    /// version deliberately. Ordinary callers want [`Store::open`].
    ///
    /// The typed functions speak the newest schema only: once a migration adds a
    /// column, a read of that entity against an older database fails on the missing
    /// column. A database held back is for inspecting and migrating, not for writing
    /// through.
    pub fn open_at_version(path: impl AsRef<Path>, target: i64) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        path::refuse_the_default_in_safe_mode(&path)?;
        refuse_a_newer_store(&path)?;

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|source| StoreError::Open {
                    path: path.clone(),
                    source: Box::new(source),
                })?;
            }
        }

        let conn = Connection::open(&path).map_err(|source| StoreError::Open {
            path: path.clone(),
            source: Box::new(source),
        })?;

        // Foreign keys are off by default in SQLite, which would make "a finding
        // cannot belong to a review that is not there" a claim nothing enforces.
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;

        migrations::migrate_to(&conn, target)?;

        Ok(Self {
            conn,
            file: path::file_id(&path),
            path,
            clock: Clock::system(),
        })
    }

    /// Where this database is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The schema version this database is at.
    pub fn schema_version(&self) -> Result<i64> {
        migrations::applied_version(&self.conn)
    }

    /// Whether the file this opened is still at its path and can still be read.
    ///
    /// The open connection cannot say: it keeps reading a file that was deleted, replaced or
    /// closed to this user. **Asked through SQLite and never by opening the file here**,
    /// because closing a second handle on it would drop the locks the open connection holds.
    pub fn still_readable(&self) -> Result<()> {
        if path::file_id(&self.path) != self.file {
            return Err(StoreError::Open {
                path: self.path.clone(),
                source: "it is not the file that was opened any more".into(),
            });
        }
        open_to_read(&self.path)?;
        Ok(())
    }

    /// How many rows the store holds, by name, for `GET /health`.
    ///
    /// **A name keeps its meaning for good**: an update is tried on a copy of the store, and
    /// every count the old version and the new one both report has to match. New names may
    /// be added.
    pub fn counts(&self) -> Result<Vec<(&'static str, i64)>> {
        [
            "reviews",
            "findings",
            "briefs",
            "drafts",
            "rules",
            "review_messages",
        ]
        .into_iter()
        .map(|table| {
            let rows =
                self.conn
                    .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                        row.get(0)
                    })?;
            Ok((table, rows))
        })
        .collect()
    }

    /// What the store's clock reads.
    ///
    /// Every time the record holds comes from here. `pub(crate)` rather than public:
    /// a caller that wants the time has [`crate::model::now`], and one that wants the
    /// *store's* idea of the time is asking to compare its own clock with the record's,
    /// which is the backdating this exists to prevent.
    pub(crate) fn now(&self) -> Timestamp {
        self.clock.now()
    }

    /// Whether this connection is enforcing foreign keys.
    pub fn foreign_keys_enforced(&self) -> Result<bool> {
        let on: i64 = self
            .conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
        Ok(on == 1)
    }
}

/// Refuse a store newer than this build, without changing a byte of it.
///
/// **Read through a connection that cannot write, and closed.** One that can write folds a
/// left-over `-wal` into the store when it closes, even if all it did was read.
///
/// **When it cannot be read, the ordinary open goes on and says why.** There may be no store
/// yet. Or a write was cut off and left a `-journal`, which has to be rolled back and which
/// this connection may not do: the ordinary open lets SQLite recover it, and
/// [`migrations::migrate_to`] reads the version again before anything of ours is written.
fn refuse_a_newer_store(path: &Path) -> Result<()> {
    match open_to_read(path) {
        Ok(found) => migrations::refuse_newer(found),
        Err(_) => Ok(()),
    }
}

/// The version of the store at `path`, through a connection that cannot write.
fn open_to_read(path: &Path) -> rusqlite::Result<i64> {
    use rusqlite::OpenFlags;

    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI,
    )?
    .query_row("PRAGMA user_version", [], |row| row.get(0))
}

/// SQLite's extended result codes for the constraint failures the store gives names to.
mod constraint {
    pub const UNIQUE: i32 = 2067;
    pub const PRIMARY_KEY: i32 = 1555;
    pub const FOREIGN_KEY: i32 = 787;
}

/// Which constraint a SQLite error broke, if it broke one.
fn broken_constraint(error: &rusqlite::Error) -> Option<i32> {
    match error {
        rusqlite::Error::SqliteFailure(failure, _) => match failure.extended_code {
            constraint::UNIQUE | constraint::PRIMARY_KEY | constraint::FOREIGN_KEY => {
                Some(failure.extended_code)
            }
            _ => None,
        },
        _ => None,
    }
}

/// True when this error is SQLite refusing a duplicate.
fn is_unique_violation(error: &rusqlite::Error) -> bool {
    matches!(
        broken_constraint(error),
        Some(constraint::UNIQUE) | Some(constraint::PRIMARY_KEY)
    )
}

/// True when this error is SQLite refusing a row whose parent is absent.
fn is_foreign_key_violation(error: &rusqlite::Error) -> bool {
    broken_constraint(error) == Some(constraint::FOREIGN_KEY)
}
