//! What the harvester needs from GitHub, and nothing more.
//!
//! The trait is deliberately narrow: five reads, no writes. **Nothing posts to GitHub
//! from here** — the harvester's whole job is to read back what a review already did. The
//! one write in Review Desk, `review-desk post` (DEV-1347), is [`crate::gh::Gh::post_review`],
//! and is deliberately not on this trait.
//!
//! The types are facts, not wire shapes. GitHub's JSON is turned into these in
//! [`crate::wire`], so a change in the API's shape lands in one module and the
//! harvesting logic stays readable.

use std::collections::BTreeSet;

use review_desk_store::{PrState, Timestamp};

use crate::error::Result;

/// What a pull request is, as GitHub has it now.
///
/// Four of these six facts are the harvester's: a review it posted was merged or closed,
/// at some time, on some head, by some author. `title` and `changed_lines` are not — they
/// are read by the local server when it starts a review from a pasted link, which is the
/// only thing the dashboard can give it.
///
/// **They are here rather than in a second trait method because they arrive in the same
/// response.** `gh api repos/OWNER/REPO/pulls/N` carries all six, so a separate method
/// would be a second identical request to read two more fields off it. `contract/README.md`
/// item S22 said this read already supplied them; it did not, and DEV-862 is where it
/// started to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub state: PrState,
    /// When it was merged or closed. `None` while it is open.
    pub state_at: Option<Timestamp>,
    /// The head commit the pull request is at now, which may be past the one reviewed.
    pub head_sha: String,
    /// The commit the pull request's base branch is at now.
    ///
    /// What `compare(base...head)` is read from to say which files are the pull request's
    /// own (DEV-1344). `None` for a response captured before it was read, which leaves
    /// that question unanswered rather than answered from the wrong range.
    pub base_sha: Option<String>,
    /// Who opened it. Used only to tell the author's reply from anyone else's.
    pub author: Option<String>,
    /// The pull request's title, as GitHub has it.
    ///
    /// `None` when the response carried none. A pull request always has a title, so this
    /// is nullable for the narrower reason that a recorded response captured before
    /// DEV-862 does not hold one — and an absent title is a fact to record as absent
    /// rather than a run to fail.
    pub title: Option<String>,
    /// Additions plus deletions, as GitHub counts them.
    ///
    /// `None` when the response carried neither figure. Summed here rather than kept
    /// apart because that is the one number the record holds — `review.changed_lines` —
    /// and the draft's word budget is computed from it.
    pub changed_lines: Option<i64>,
}

/// An account at GitHub. The id decides: a login can be given up and taken by somebody else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub login: String,
}

/// Whose a pull request is, seen by the account that asks (DEV-2124). One answer, so the author,
/// the account and the commit are of the same moment and the same `gh` login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whose {
    /// The commit the pull request is at.
    pub head_sha: String,
    /// Who opened it. `None` for an account that is gone, and for a bot.
    pub author: Option<Account>,
    /// Who asks: the account that a review would be posted as.
    pub account: Option<Account>,
    /// GitHub's own word on whether that is the same person.
    pub viewer_did_author: bool,
}

impl Whose {
    /// **The one place that says a review is a self-review.** Both ids are there and are the
    /// same, and GitHub says so as well. Anything less is somebody else's pull request, which
    /// needs the developer's sign-off.
    pub fn is_own(&self) -> bool {
        self.viewer_did_author
            && match (&self.author, &self.account) {
                (Some(author), Some(account)) => author.id > 0 && author.id == account.id,
                _ => false,
            }
    }
}

/// One review comment thread, rooted at the comment a finding was posted as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewThread {
    /// The id of the thread's first comment — the one a finding links to.
    pub root_comment_id: String,
    pub resolved: bool,
    /// Who resolved it, where GitHub says.
    pub resolved_by: Option<String>,
    /// Every comment after the first, oldest first.
    pub replies: Vec<Reply>,
    /// The commit the thread's first comment was posted on — GitHub's
    /// `original_commit_id`. DEV-1344: the baseline a later code change is measured from,
    /// so that a commit made between reading and posting is never credited to the author.
    /// `None` for a response captured before it was read.
    pub original_commit: Option<String>,
}

/// One reply in a thread, kept exactly as it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub id: String,
    pub author: Option<String>,
    /// The reply, verbatim. The harvester does not summarise, trim or classify it.
    pub body: String,
    pub created_at: Option<Timestamp>,
}

/// Two commits compared: what happened between the commit a review read and the one
/// the pull request is at now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    /// GitHub's comparison status: `ahead`, `behind`, `identical` or `diverged`.
    pub status: String,
    /// The commits after the base, oldest first.
    ///
    /// **GitHub returns at most 250 of them on this endpoint**, so this can be shorter
    /// than [`Comparison::total_commits`]. A caller that needs the whole range has to say
    /// so rather than treat a truncated list as the answer.
    pub commits: Vec<Commit>,
    /// How many commits the range holds, as GitHub counts it. `None` when the response
    /// carried no count — a recording captured before it was read.
    pub total_commits: Option<i64>,
    pub files: Vec<ChangedFile>,
}

impl Comparison {
    /// The changed file at this path, if it changed.
    pub fn file(&self, path: &str) -> Option<&ChangedFile> {
        self.files.iter().find(|file| file.path == path)
    }
}

/// One commit in a comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    /// Whether the commit has more than one parent: a merge, which is how base-branch
    /// work arrives in a range. `false` for a response that carried no parents.
    pub is_merge: bool,
    pub committed_at: Option<Timestamp>,
    /// The commit message's first line, as GitHub sent it.
    ///
    /// `None` when the response carried no message. A commit always has one, so this is
    /// nullable for the narrower reason `PullRequest::title` is: a response captured
    /// before DEV-873 read it does not hold one, and an absent summary is a fact to
    /// record as absent rather than a run to fail.
    pub summary: Option<String>,
}

/// One file that changed between the two commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    /// GitHub's word for what happened to it: `modified`, `added`, `removed`, …
    pub status: String,
    /// Where it was before, when GitHub reports it `renamed`.
    pub previous_path: Option<String>,
    /// Additions plus deletions in this file, as GitHub counts them. `None` when the
    /// response carried no count.
    pub changes: Option<i64>,
    /// The line numbers **in the reviewed commit** whose content is gone: removed, or
    /// replaced. A finding pointing at one of these has had its own lines changed; a
    /// finding elsewhere in the file has only had the file change around it.
    pub changed_lines: BTreeSet<i64>,
}

impl ChangedFile {
    /// Whether the content at this line of the reviewed commit is still there.
    ///
    /// A finding with no line number is treated as "the file changed, its lines did
    /// not" — a claim about a whole file has no lines to have changed.
    pub fn touches_line(&self, line: Option<i64>) -> bool {
        line.is_some_and(|line| self.changed_lines.contains(&line))
    }
}

/// One commit's files, used to say which commit changed a finding's file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFiles {
    pub sha: String,
    pub committed_at: Option<Timestamp>,
    pub paths: Vec<String>,
}

/// A file as it stood at one commit. DEV-1344.
///
/// Three answers, because they mean three different things to a finding: the commit is
/// gone (the history was rewritten), the commit is there and the file is not (it was
/// deleted or moved), or the file is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobAt {
    /// GitHub has no such commit.
    CommitMissing,
    /// The commit is there; no file at this path in it.
    PathMissing,
    /// The file, by its git blob id, and its text where GitHub sent it whole.
    Blob {
        /// Git's own blob SHA, which is equal for equal contents and only for them.
        oid: String,
        /// `None` for a binary file or one too large for GitHub to send.
        text: Option<String>,
    },
}

/// The reads Review Desk makes of GitHub. Five, all read-only.
///
/// **There is no write here.** "The harvester and the server never post to GitHub" is a
/// property of this trait rather than a promise in a comment: the harvester reads back what
/// a review already did, and the local server reads a pull request to start a review from a
/// link. The one write — posting the approved review, through `review-desk post` — is
/// [`crate::gh::Gh::post_review`], which neither of them is handed. Asking for a reviewer
/// and filing a ticket still belong to whatever drives the session.
pub trait GitHub {
    /// The pull request's state, when it reached it, where its head is now, and the title
    /// and changed-line count the local server records when it starts a review.
    fn pull_request(&self, repo: &str, pr: i64) -> Result<PullRequest>;

    /// Every review comment thread on the pull request.
    fn review_threads(&self, repo: &str, pr: i64) -> Result<Vec<ReviewThread>>;

    /// What changed between two commits.
    fn compare(&self, repo: &str, base: &str, head: &str) -> Result<Comparison>;

    /// One commit's files.
    fn commit(&self, repo: &str, sha: &str) -> Result<CommitFiles>;

    /// One file at one commit, by content. DEV-1344: what "did this file change" is
    /// answered from, rather than from a comparison that carries upstream work.
    fn blob(&self, repo: &str, commit: &str, path: &str) -> Result<BlobAt>;

    /// Whose the pull request is. An error is no answer, and never means "your own".
    fn whose(&self, repo: &str, pr: i64) -> Result<Whose>;
}
