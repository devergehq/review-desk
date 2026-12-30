//! **The only module in this crate that calls `review-desk-store`.**
//!
//! Two reasons it is one file. The project's first rule of interaction is that the store
//! crate is the only code that opens the database, and a server with store calls spread
//! across a dozen handlers makes that rule hard to check. The second was immediate: this
//! crate was built against the store before DEV-860 landed, and when it landed the whole
//! rebase was two edits in this file and two in a test seed. The rule paid for itself
//! once already; it is kept for the next time.
//!
//! The wrappers are thin. They add exactly what the handlers need and the store does not
//! owe them: a lock around the one connection, and the contract's refusals for states the
//! store expresses as an absent row.

use std::sync::{Arc, Mutex};

use review_desk_store::{
    Actor, Brief, Caller, Decision, DecisionMade, DiffAtHead, Disposition, Draft, DraftHistory,
    DraftSection, DraftShown, DraftThread, DuplicateRounds, Finding, FindingInRound, FoldedRound,
    FreshSessionRequest, FullReview, HeadUpdates, MacName, NewDraft, NewOutcome, NitTicket,
    NotForSigning, Notice, NoticeEnd, OpenedReview, Outcome, PostedReview, ProblemStatement,
    RepoSummary, Review, ReviewAtLayer, ReviewAtStep, ReviewEvent, ReviewFacts, ReviewLayer,
    ReviewLayerName, ReviewMessage, ReviewProvenance, ReviewRequest, ReviewTimings, ReviewsShown,
    RoundCommit, RoundSummary, Rule, RuleCounts, RuleStage, RulesSummary, Store, StoreError, Taken,
    TicketedAndApproved, Timestamp,
};

use serde_json::{json, Map, Value};

use crate::error::{ApiError, Code};

/// Who the server records as having decided.
///
/// **Always the developer, and there is no code path that chooses otherwise** — the same
/// argument as [`SIGN_OFF_ACTOR`], for the same reason. Keeping, cutting, regrading and
/// rewriting a finding are the developer's decisions, made in the dashboard, and the store
/// refuses any other actor. An endpoint that could be told whose decision to record would
/// be one that could be told the wrong one.
pub const DECIDING_ACTOR: Actor = Actor::Developer;

/// Who the server records as having signed off.
///
/// **Always the developer, and there is no code path that chooses otherwise.** Only the
/// developer may confirm a brief or approve a draft — Patrick, 9 October 2026 — and the
/// dashboard's API is where that happens; `review-desk brief confirm` no longer exists.
/// The store refuses any other actor, so this is a constant rather than an argument: a
/// sign-off endpoint that could be told whose signature to record would be one that could
/// be told the wrong one.
pub const SIGN_OFF_ACTOR: Actor = Actor::Developer;

/// The open database, shared by every worker thread.
///
/// One connection behind a mutex, rather than a connection per thread. SQLite serialises
/// writes anyway, this server has one user, and a pool would mean the store crate handing
/// out connections — which is a change to the store, and DEV-861 is not allowed one.
#[derive(Debug, Clone)]
pub struct Records {
    store: Arc<Mutex<Store>>,
}

impl Records {
    /// Wrap an open store.
    pub fn new(store: Store) -> Self {
        Records {
            store: Arc::new(Mutex::new(store)),
        }
    }

    /// Run one piece of work against the store.
    ///
    /// A poisoned lock means a worker thread panicked while holding it, so what the
    /// database holds is unknown. That is Review Desk being unable to run rather than a
    /// refusal, which is what `store_unavailable` means.
    fn with<T>(&self, work: impl FnOnce(&Store) -> Result<T, StoreError>) -> Result<T, ApiError> {
        let store = self.store.lock().map_err(|_| ApiError {
            code: Code::StoreUnavailable,
            message: "the database lock was left poisoned by a failed request".to_string(),
            field: None,
            expected: None,
        })?;
        work(&store).map_err(ApiError::from)
    }

    /// The schema version, for the health endpoint. The cheapest honest proof that the
    /// database is open and migrated, rather than that the process is merely running.
    pub fn schema_version(&self) -> Result<i64, ApiError> {
        self.with(|store| store.schema_version())
    }

    /// The store as `GET /health` reports it: its path, its version and its row counts, all
    /// read for this answer.
    pub fn health(&self) -> Result<Value, ApiError> {
        self.with(|store| {
            store.still_readable()?;
            let counts: Map<String, Value> = store
                .counts()?
                .into_iter()
                .map(|(name, rows)| (name.to_string(), rows.into()))
                .collect();
            Ok(json!({
                "path": store.path().display().to_string(),
                "version": store.schema_version()?,
                "counts": counts,
            }))
        })
    }

    /// See [`Store::remove_unfinished_copies`].
    pub fn remove_unfinished_copies(&self) -> Result<(), ApiError> {
        self.with(Store::remove_unfinished_copies)
    }

    /// See [`Store::note_mac`].
    pub fn note_mac(&self, caller: &Caller) -> Result<(), ApiError> {
        self.with(|store| store.note_mac(caller))
    }

    /// See [`Store::old_rows_mac`].
    pub fn old_rows_mac(&self) -> Result<Option<String>, ApiError> {
        self.with(|store| store.old_rows_mac())
    }

    /// The store's path, which is known when nothing in it can be read.
    pub fn path(&self) -> String {
        self.store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .path()
            .display()
            .to_string()
    }

    // -- reviews ------------------------------------------------------------------

    /// Open the review for this head commit: the one already on the record, the unposted
    /// round whose head moves to it, or a new round, carrying whatever facts the caller
    /// knew. `review open` in the command line is the same call, so the two surfaces cannot
    /// disagree about what "the same review" is.
    ///
    /// **[`DiffAtHead::Unsaid`], and this surface has no way to say otherwise.** The
    /// command line's `--diff-unchanged` is for a caller watching GitHub that has compared
    /// the pull request's own diff against its base and found it unchanged; `POST /reviews`
    /// is the developer starting a review from the dashboard, which is never that. A
    /// parameter nothing could vary would be a choice offered to a screen that has nothing
    /// to decide.
    pub fn open_review(
        &self,
        repo: &str,
        pr: i64,
        head_sha: &str,
        facts: &ReviewFacts,
    ) -> Result<OpenedReview, ApiError> {
        self.with(|store| store.open_review_with(repo, pr, head_sha, facts, DiffAtHead::Unsaid))
    }

    /// Record what is known about the pull request, leaving a fact left `None` as it was.
    ///
    /// Used by `POST /reviews` to fill in only what the record has no answer for, after
    /// the review has been opened. Separate from `open_review` because the two cases are
    /// different: what the caller stated is written whatever is there, and what was
    /// resolved from GitHub fills a gap and never replaces an answer.
    pub fn set_review_facts(&self, id: i64, facts: &ReviewFacts) -> Result<Review, ApiError> {
        self.with(|store| store.set_review_facts(id, facts))
    }

    /// One review by id, as a refusal when it is not there.
    pub fn review(&self, id: i64) -> Result<Review, ApiError> {
        self.with(|store| store.find_review_by_id(id))?
            .ok_or_else(|| ApiError::not_found(format!("no review with id {id}")))
    }

    /// A review, its layers, its brief, its findings, its outcomes and its draft, in one
    /// read. The contract's "each screen is one GET" rests on this being one read.
    pub fn full_review(&self, id: i64) -> Result<FullReview, ApiError> {
        self.review(id)?;
        self.with(|store| store.full_review(id))
    }

    /// Where the review's understanding came from: its sources, the ticket's criteria, the
    /// description lint's results and the change map, in one read.
    ///
    /// Written only by the command line. The dashboard reads it and decides nothing about
    /// it, which is why no operation in the contract writes it.
    pub fn review_provenance(&self, id: i64) -> Result<ReviewProvenance, ApiError> {
        self.with(|store| store.review_provenance(id))
    }

    /// Dismiss a review, with the developer's reason. `POST /reviews/{id}/dismiss`.
    ///
    /// **The developer's act, and there is no other caller.** Like [`SIGN_OFF_ACTOR`] and
    /// [`DECIDING_ACTOR`], nothing here chooses whose dismissal to record, because the
    /// store records no actor for one: the dashboard's API is the only way to dismiss a
    /// review, and a review session cannot reach it — the command line has no path to this
    /// and `a_session_cannot_remove_a_review` asserts it has none.
    pub fn dismiss_review(&self, id: i64, reason: &str) -> Result<Review, ApiError> {
        self.with(|store| store.dismiss_review(id, reason))
    }

    /// Bring a dismissed review back. `POST /reviews/{id}/restore`.
    pub fn restore_review(&self, id: i64) -> Result<Review, ApiError> {
        self.with(|store| store.restore_review(id))
    }

    /// Who has this review, if a dispatcher took it. For the page, which is on no Mac.
    pub fn taken(&self, id: i64, caller: &Caller) -> Result<Option<Taken>, ApiError> {
        self.with(|store| store.taken(id, caller))
    }

    /// Release a review the page showed as taken. `POST /reviews/{id}/release`.
    ///
    /// **The developer's act, and there is no other caller.** A dispatcher releases what its
    /// own Mac took through the command line, which is recorded as the Mac's.
    pub fn release_taking(&self, id: i64, taking_id: i64) -> Result<Taken, ApiError> {
        self.with(|store| store.release_taking(id, taking_id))
    }

    /// Delete a review that never got past being requested, and every row under it.
    /// `DELETE /reviews/{id}`.
    ///
    /// Refused by the store unless the review holds nothing — no brief, no finding, no
    /// draft and no review posted on GitHub — and the refusal says what it is
    /// holding. The handler does not repeat that judgement:
    /// two opinions about what "never started" means is how the page comes to offer a
    /// button the API refuses.
    pub fn delete_review(&self, id: i64) -> Result<Review, ApiError> {
        self.with(|store| store.delete_review(id))
    }

    /// The sequence numbers of a review's findings on one path.
    ///
    /// The change map's `finding_seqs`, read from the findings rather than stored against
    /// the entry — so a finding listed on a file is one that exists and names that file.
    pub fn findings_on_path(&self, id: i64, path: &str) -> Result<Vec<i64>, ApiError> {
        self.with(|store| store.findings_on_path(id, path))
    }

    /// The state of the one ticket covering this review's held-back nits.
    pub fn nit_ticket(&self, id: i64) -> Result<NitTicket, ApiError> {
        self.with(|store| store.nit_ticket(id))
    }

    /// Ask for that ticket, or record the one that was filed.
    pub fn request_nit_ticket(
        &self,
        id: i64,
        ticket_id: Option<&str>,
    ) -> Result<NitTicket, ApiError> {
        self.with(|store| store.request_nit_ticket(id, ticket_id))
    }

    // -- the inbox ----------------------------------------------------------------

    /// Reviews whose brief is written and not yet confirmed. Layer 2, waiting on the
    /// developer.
    pub fn reviews_with_unconfirmed_brief(&self) -> Result<Vec<Review>, ApiError> {
        self.with(|store| store.reviews_with_unconfirmed_brief(None))
    }

    /// Reviews whose draft is at this status.
    pub fn reviews_with_draft_status(
        &self,
        status: review_desk_store::DraftStatus,
    ) -> Result<Vec<Review>, ApiError> {
        self.with(|store| store.reviews_with_draft_status(status, None))
    }

    /// Reviews an author or the harvester has acted on since a posted review.
    ///
    /// **What a later posted round has already answered does not count as having been
    /// acted on**, so a review whose every recorded act is one of those is not here at all.
    /// Two halves: a code change at a commit that round read (DEV-983), and anything else
    /// the author or the harvester recorded before that round opened (DEV-990). The store's
    /// own doc carries both and what each errs toward.
    pub fn reviews_with_author_activity(&self) -> Result<Vec<Review>, ApiError> {
        self.with(|store| store.reviews_with_author_activity(None, None))
    }

    /// What an author or the harvester did on one review that is still the developer's to
    /// read, in the order the item lists them.
    ///
    /// **The same clause that decided the review belongs in that group decides which of
    /// its outcomes the item names.** `InboxReplyItem.events` has `minItems: 1`, so a
    /// second reading here — the actor filter this replaced, which could ask neither
    /// DEV-983's question nor DEV-990's — would serve an item the group counted and the
    /// page then had to drop.
    pub fn author_activity(&self, id: i64) -> Result<Vec<Outcome>, ApiError> {
        self.with(|store| store.author_activity(id))
    }

    /// The newest round of a pull request, whatever became of it.
    ///
    /// What an `author_replies` item needs to say which round the queue's row is: that array
    /// is the one that can be about an older round, and the row is always the newest. The
    /// store counts every round, dismissed or finished, and its own doc carries why.
    pub fn newest_round(&self, repo: &str, pr: i64) -> Result<Option<Review>, ApiError> {
        self.with(|store| store.newest_round(repo, pr))
    }

    /// Reviews a session is still working on, with the layer each is at.
    pub fn reviews_in_progress(&self) -> Result<Vec<ReviewAtLayer>, ApiError> {
        self.with(|store| store.reviews_in_progress(None))
    }

    /// The newest round of every pull request still on the desk.
    ///
    /// **The candidates for the Inbox's `awaiting_session`, not the group itself.** The
    /// group is these minus the pull requests the five groups above were served for, and
    /// that subtraction is made in `api.rs` against the items it has just built — the
    /// store's own doc carries why it cannot be made against five more reads of the record.
    pub fn newest_rounds_in_play(&self) -> Result<Vec<Review>, ApiError> {
        self.with(|store| store.newest_rounds_in_play(None))
    }

    /// Every review GitHub has asked for that nothing on the desk answers.
    ///
    /// **The other half of the Inbox's `awaiting_session` candidates**, and the same
    /// division of labour as the query above: the store answers what is outstanding — not
    /// withdrawn, no round opened since, and the pull request not merged, closed or out of
    /// play — and `api.rs` subtracts the pull requests this answer has already drawn
    /// somewhere else. DEV-996.
    pub fn open_review_requests(&self) -> Result<Vec<ReviewRequest>, ApiError> {
        self.with(|store| store.open_review_requests())
    }

    /// Posted reviews whose pull request has not been merged or closed, newest posting
    /// first, with what has come back on each.
    ///
    /// The Inbox's "Waiting on the author". Only the newest round of a pull request, so
    /// one pull request is one item; the store's own doc has the argument.
    pub fn posted_reviews_awaiting_author(&self) -> Result<Vec<PostedReview>, ApiError> {
        self.with(|store| store.posted_reviews_awaiting_author(None))
    }

    /// Every review on the record, newest first, with the step it has reached, and
    /// whether the dismissed ones are wanted. `GET /reviews`.
    pub fn reviews_at_step(
        &self,
        repo: Option<&str>,
        shown: ReviewsShown,
    ) -> Result<Vec<ReviewAtStep>, ApiError> {
        self.with(|store| store.reviews_at_step(repo, shown))
    }

    /// Why nothing on this review may be signed off, or `None` when it may.
    ///
    /// The draft screen draws its sentence from this and the store's own guard refuses
    /// from it, which is what stops the page offering a sign-off the API would refuse.
    pub fn not_for_signing(&self, id: i64) -> Result<Option<NotForSigning>, ApiError> {
        self.with(|store| store.not_for_signing(id))
    }

    /// Nit tickets filed since a time, for the Inbox's "handled without you".
    pub fn filed_nit_tickets(&self, since: Timestamp) -> Result<Vec<NitTicket>, ApiError> {
        self.with(|store| store.filed_nit_tickets(None, Some(since)))
    }

    /// When this review's draft last became ready for the developer.
    ///
    /// The queue's age cell on a draft waiting to be signed off, which read "no time
    /// recorded" until DEV-890: the draft holds `approved_at`, `sent_back_at` and
    /// `posted_at`, and had no time for the one state the developer is waiting in.
    pub fn draft_ready_at(&self, review_id: i64) -> Result<Option<Timestamp>, ApiError> {
        self.with(|store| store.draft_ready_at(review_id))
    }

    /// How long one review has taken, with all seven layers and their passes.
    pub fn review_timings(&self, review_id: i64) -> Result<ReviewTimings, ApiError> {
        self.with(|store| store.review_timings(review_id))
    }

    /// Every finished review's timings, newest first. `GET /timings`.
    pub fn finished_review_timings(
        &self,
        repo: Option<&str>,
    ) -> Result<Vec<(Review, ReviewTimings)>, ApiError> {
        self.with(|store| store.finished_review_timings(repo))
    }

    /// Every repository Review Desk holds a record for.
    pub fn list_repos(&self) -> Result<Vec<RepoSummary>, ApiError> {
        self.with(|store| store.list_repos())
    }

    // -- briefs -------------------------------------------------------------------

    /// The review's brief, or `None` when nothing has written one.
    ///
    /// For a read that has something to say either way — the Inbox dates a brief waiting
    /// to be confirmed from the brief itself when the step carries no time.
    pub fn find_brief(&self, review_id: i64) -> Result<Option<Brief>, ApiError> {
        self.with(|store| store.find_brief(review_id))
    }

    /// The review's brief, or a `conflict`.
    ///
    /// The contract gives `confirmBrief` a 409 for "the review has no brief to confirm",
    /// which the store reports as an absent row. A caller that asked to confirm a brief
    /// that was never written has made a request about a review that does exist, so 404
    /// would be the wrong answer and the contract says as much.
    pub fn brief_to_confirm(&self, review_id: i64) -> Result<Brief, ApiError> {
        self.with(|store| store.find_brief(review_id))?
            .ok_or_else(|| {
                ApiError::conflict(format!("review {review_id} has no brief to confirm"))
            })
    }

    /// Confirm the brief. The developer's act at layer 2, and a sign-off: see
    /// [`SIGN_OFF_ACTOR`].
    ///
    /// `shown` is the brief's hash as the page was served it; a brief that has changed
    /// since is refused and nothing is written.
    pub fn confirm_brief(&self, review_id: i64, shown: &str) -> Result<Brief, ApiError> {
        self.with(|store| store.confirm_brief(review_id, SIGN_OFF_ACTOR, shown))
    }

    /// The problem half of a review's brief.
    ///
    /// A review that exists and has no brief is a **conflict**, not a 404, for the reason
    /// [`Records::brief_to_confirm`] gives: the caller asked about a review that is there.
    /// The store reports an absent brief as `NotFound`, which this crate serves as 404, so
    /// the absence is read here rather than mapped from the store's error.
    ///
    /// `find_problem_statement` rather than `problem_statement`, so telling the two apart
    /// costs one read of the brief instead of two. A brief is a dozen statements to read
    /// now that it carries every row the three pages draw.
    pub fn problem_statement(&self, review_id: i64) -> Result<ProblemStatement, ApiError> {
        self.with(|store| store.find_problem_statement(review_id))?
            .ok_or_else(|| {
                ApiError::conflict(format!(
                    "review {review_id} has no brief, so it has no problem statement"
                ))
            })
    }

    // -- findings and outcomes ----------------------------------------------------

    /// One finding by review and sequence number.
    pub fn finding(&self, review_id: i64, seq: i64) -> Result<Finding, ApiError> {
        self.with(|store| store.find_finding(review_id, seq))?
            .ok_or_else(|| ApiError::not_found(format!("review {review_id} has no finding {seq}")))
    }

    /// Every finding on a review, in sequence order.
    pub fn findings(&self, review_id: i64) -> Result<Vec<Finding>, ApiError> {
        self.with(|store| store.list_findings(review_id))
    }

    /// Move a finding between the draft, held back and suppressed.
    pub fn set_finding_disposition(
        &self,
        review_id: i64,
        seq: i64,
        disposition: Disposition,
        reason: Option<String>,
    ) -> Result<Finding, ApiError> {
        self.with(|store| store.set_finding_disposition(review_id, seq, disposition, reason))
    }

    /// Record what became of a finding.
    pub fn add_outcome(&self, review_id: i64, seq: i64, new: NewOutcome) -> Result<(), ApiError> {
        self.with(|store| {
            store
                .add_outcome(review_desk_store::FindingRef { review_id, seq }, new)
                .map(|_| ())
        })
    }

    /// Every finding of a round, with the round it was carried from, how many consecutive
    /// rounds it has been open, and whether it is late.
    ///
    /// **One call, not one query.** It walks each carried finding's chain to count the
    /// rounds it has been open, so it is a handful of primary-key reads per finding rather
    /// than a single statement. That is deliberate: the count is derived so it cannot
    /// drift, and one developer's SQLite file serves a page in well under the time a
    /// stored copy would cost in correctness. What it does keep is the contract's rule
    /// that each screen is one *GET* — the handler makes this call once.
    pub fn findings_in_round(&self, review_id: i64) -> Result<Vec<FindingInRound>, ApiError> {
        self.with(|store| store.findings_in_round(review_id))
    }

    // -- rounds -------------------------------------------------------------------

    /// Every round of a pull request, oldest first, with what each posted and what came
    /// back.
    pub fn rounds(&self, repo: &str, pr: i64) -> Result<Vec<RoundSummary>, ApiError> {
        self.with(|store| store.rounds(repo, pr))
    }

    /// The commits recorded between the previous round's head commit and this one's.
    ///
    /// **Read, never fetched.** `review-desk round commits` reads GitHub and records them;
    /// this server has one GitHub read and it is `POST /reviews`.
    pub fn round_commits(&self, review_id: i64) -> Result<Vec<RoundCommit>, ApiError> {
        self.with(|store| store.list_round_commits(review_id))
    }

    /// Every pull request with more than one unposted round, and what the tidy would do.
    ///
    /// A read. The acts it proposes are `fold_round` below and the dismissal that already
    /// exists, and both are the developer's.
    pub fn duplicate_rounds(&self, repo: Option<&str>) -> Result<Vec<DuplicateRounds>, ApiError> {
        self.with(|store| store.duplicate_rounds(repo))
    }

    /// Fold an extra unposted round into its pull request's newest round.
    ///
    /// **The store decides whether it may be folded**, and this passes the refusal through
    /// — the newest round, a round that posted and a round holding work are each refused by
    /// name. A screen that judged it here would offer a button the API refuses.
    pub fn fold_round(&self, review_id: i64) -> Result<FoldedRound, ApiError> {
        self.with(|store| store.fold_round(review_id))
    }

    /// What has happened to this round's head commit, with the counts the page reads.
    ///
    /// **Read, never computed here.** The moves are written by whatever opened the review
    /// on a new commit — `review open`, which is the dispatcher's call — and the commit
    /// count comes from the round's own recorded commits. This server reads no GitHub.
    /// The review's evidence runs, newest first (DEV-1550).
    pub fn list_evidence_runs(
        &self,
        review_id: i64,
    ) -> Result<Vec<review_desk_store::EvidenceRun>, ApiError> {
        self.with(|store| store.list_evidence_runs(review_id))
    }

    /// One run, its document parsed, and what is known of its files.
    pub fn evidence_run_whole(
        &self,
        review_id: i64,
        run: i64,
    ) -> Result<
        (
            review_desk_store::EvidenceRun,
            serde_json::Value,
            review_desk_store::ChangedFiles,
        ),
        ApiError,
    > {
        self.with(|store| {
            let row = store.get_evidence_run(review_id, Some(run))?;
            let document = store.evidence_value(review_id, run)?;
            let changed = store.evidence_files_changed(review_id, run)?;
            Ok((row, document, changed))
        })
    }

    /// The evidence a review's page is drawn with, and whether it is stale.
    pub fn review_evidence(
        &self,
        review_id: i64,
    ) -> Result<Option<review_desk_store::ReviewEvidence>, ApiError> {
        self.with(|store| store.review_evidence(review_id))
    }

    /// Where a run's file is on this machine, if the run names it and it is still there.
    pub fn evidence_file(
        &self,
        review_id: i64,
        run: i64,
        path: &str,
    ) -> Result<std::path::PathBuf, ApiError> {
        self.with(|store| store.evidence_file(review_id, run, path))
    }

    pub fn head_updates(&self, review_id: i64) -> Result<HeadUpdates, ApiError> {
        self.with(|store| store.head_updates(review_id))
    }

    /// The findings held back from this review's draft.
    pub fn held_back_findings(&self, review_id: i64) -> Result<Vec<i64>, ApiError> {
        self.with(|store| store.held_back_findings(review_id))
    }

    // -- the review's layers ------------------------------------------------------

    /// All seven layers of a review, in order, written or not.
    pub fn review_layers(&self, review_id: i64) -> Result<Vec<ReviewLayer>, ApiError> {
        self.with(|store| store.list_review_layers(review_id))
    }

    // -- drafts -------------------------------------------------------------------

    /// The review's draft, as a refusal when there is none.
    pub fn draft(&self, review_id: i64) -> Result<Draft, ApiError> {
        self.with(|store| store.find_draft(review_id))?
            .ok_or_else(|| ApiError::not_found(format!("review {review_id} has no draft")))
    }

    /// Replace the draft's body.
    ///
    /// `NewDraft::status` only accepts `drafting` and `ready`, which is where the
    /// sign-off boundary is enforced: whatever writes a draft cannot approve it by
    /// writing a status.
    ///
    /// The developer's, so what they changed stays when a session writes the draft again.
    pub fn save_edited_draft(
        &self,
        review_id: i64,
        new: NewDraft,
        started_from: Option<i64>,
    ) -> Result<Draft, ApiError> {
        self.with(|store| store.save_edited_draft(review_id, new, started_from))
    }

    /// Every version of the draft, and what the page says about whose text it is.
    pub fn draft_history(&self, review_id: i64) -> Result<DraftHistory, ApiError> {
        self.with(|store| store.draft_history(review_id))
    }

    /// Make an earlier version the draft again. The developer's act, like a save.
    pub fn bring_back_draft(&self, review_id: i64, version: i64) -> Result<Draft, ApiError> {
        self.with(|store| store.bring_back_draft(review_id, version))
    }

    /// Which version a draft is that was read before.
    pub fn version_of(&self, draft: &Draft) -> Result<Option<i64>, ApiError> {
        self.with(|store| store.version_of(draft))
    }

    /// Approve the draft and record the event it is to be posted as. A sign-off: see
    /// [`SIGN_OFF_ACTOR`]. **This does not post.**
    ///
    /// `shown` is what the page showed; a draft that has moved since is refused and
    /// nothing is written. See [`DraftShown`].
    pub fn approve_draft(
        &self,
        review_id: i64,
        event: ReviewEvent,
        shown: &DraftShown,
    ) -> Result<Draft, ApiError> {
        self.with(|store| store.approve_draft(review_id, event, SIGN_OFF_ACTOR, shown))
    }

    // **No `draft_shown` here, on purpose.** A page's `shown` is hashed from the draft and
    // threads it serves — `review_desk_store::shown_of` in `Api::draft_detail` — and a method
    // that read it again would be the way back to the bug DEV-1346's self-review found: body
    // A served beside B's `shown`. Removed so that reintroducing it is a decision, not a call.

    /// Send the draft back to the session with a note, and keep the note in the review's
    /// conversation.
    ///
    /// **The send-back first, so a refused one leaves no message saying it happened.** The
    /// note is the same words either way; the message is what puts them beside the
    /// questions and answers on the page. DEV-1141: send-back is one kind of message.
    pub fn send_back_draft(
        &self,
        review_id: i64,
        note: &str,
        shown: &DraftShown,
    ) -> Result<Draft, ApiError> {
        self.with(|store| {
            let draft = store.send_back_draft(review_id, note, shown)?;
            store.record_send_back_message(review_id, note)?;
            Ok(draft)
        })
    }

    /// The developer's request for a fresh session on this review, if there is one.
    pub fn fresh_session_request(
        &self,
        review_id: i64,
    ) -> Result<Option<FreshSessionRequest>, ApiError> {
        self.with(|store| store.fresh_session_request(review_id))
    }

    /// When the review's session last checked for messages, if anything has. DEV-1381.
    ///
    /// Read only: `review-desk message list --unread --review` is what stamps it, and
    /// nothing the page sends can.
    pub fn messages_checked_at(&self, review_id: i64) -> Result<Option<i64>, ApiError> {
        self.with(|store| store.messages_checked_at(review_id))
    }

    /// The developer asks for a fresh session.
    pub fn request_fresh_session(&self, review_id: i64) -> Result<FreshSessionRequest, ApiError> {
        self.with(|store| store.request_fresh_session(review_id))
    }

    /// Every message on a review, oldest first.
    pub fn messages(&self, review_id: i64) -> Result<Vec<ReviewMessage>, ApiError> {
        self.with(|store| store.messages(review_id))
    }

    /// The developer asks the review's session something.
    pub fn ask_session(
        &self,
        review_id: i64,
        step: ReviewLayerName,
        about: Option<review_desk_store::About>,
        body: &str,
        caller: &Caller,
    ) -> Result<ReviewMessage, ApiError> {
        self.with(|store| store.ask_session_from(review_id, step, about, body, caller))
    }

    /// See [`Store::notice_for`].
    pub fn notice_for(
        &self,
        question: &review_desk_store::Handover,
        mac: &str,
        text: &str,
    ) -> Result<Notice, ApiError> {
        self.with(|store| store.notice_for(question, mac, text))
    }

    /// See [`Store::end_notice`].
    pub fn end_notice(&self, notice: &Notice, end: NoticeEnd) -> Result<(), ApiError> {
        self.with(|store| store.end_notice(notice, end))
    }

    /// See [`Store::taken_on`].
    pub fn taken_on(
        &self,
        caller: &Caller,
    ) -> Result<std::collections::HashMap<i64, String>, ApiError> {
        self.with(|store| store.taken_on(caller))
    }

    /// See [`Store::session_mac`].
    pub fn session_mac(&self, review_id: i64) -> Result<Option<MacName>, ApiError> {
        self.with(|store| store.session_mac(review_id))
    }

    /// Every question that may be handed to its session now — DEV-1383.
    pub fn messages_to_hand_over(&self) -> Result<Vec<review_desk_store::Handover>, ApiError> {
        self.with(|store| store.messages_to_hand_over())
    }

    /// One question, if it may be handed to its session now.
    pub fn message_to_hand_over(
        &self,
        review_id: i64,
        seq: i64,
    ) -> Result<Option<review_desk_store::Handover>, ApiError> {
        self.with(|store| store.message_to_hand_over(review_id, seq))
    }

    /// Record that Allele handed a question to the session.
    pub fn record_handover(&self, review_id: i64, seq: i64) -> Result<ReviewMessage, ApiError> {
        self.with(|store| store.record_handover(review_id, seq))
    }

    /// The blocks the draft body is composed of, in order.
    pub fn draft_sections(&self, review_id: i64) -> Result<Vec<DraftSection>, ApiError> {
        self.with(|store| store.draft_sections(review_id))
    }

    /// The inline threads the draft hands over, in severity order.
    pub fn posted_shots(
        &self,
        review_id: i64,
    ) -> Result<Vec<review_desk_store::PostedShot>, ApiError> {
        self.with(|store| store.posted_shots(review_id))
    }

    pub fn draft_threads(&self, review_id: i64) -> Result<Vec<DraftThread>, ApiError> {
        self.with(|store| store.draft_threads(review_id))
    }

    /// Whether the stored body is no longer what the draft's blocks compose to.
    pub fn draft_body_is_stale(&self, review_id: i64) -> Result<bool, ApiError> {
        self.with(|store| store.draft_body_is_stale(review_id))
    }

    /// Record the developer's decision about one finding, and recompose the draft.
    ///
    /// One transaction in the store: the finding, the block, the body and the outcome that
    /// says who decided are one step. Recorded as [`DECIDING_ACTOR`].
    pub fn decide_finding(
        &self,
        review_id: i64,
        seq: i64,
        decision: &Decision,
    ) -> Result<DecisionMade, ApiError> {
        self.decide_finding_prompted(review_id, seq, decision, None)
    }

    /// [`Records::decide_finding`], with the suggestion that prompted it — DEV-1334. The
    /// same store call; the prompt only adds which reply's suggestion it was.
    pub fn decide_finding_prompted(
        &self,
        review_id: i64,
        seq: i64,
        decision: &Decision,
        prompted: Option<review_desk_store::PromptedBy>,
    ) -> Result<DecisionMade, ApiError> {
        self.with(|store| {
            store.decide_finding_prompted(review_id, seq, decision, prompted, DECIDING_ACTOR)
        })
    }

    /// Add a finding the developer chose from the conversation — DEV-1334. Recorded as
    /// [`DECIDING_ACTOR`]: adding a finding to *To post* is a decision like the others.
    pub fn add_finding_from_conversation(
        &self,
        review_id: i64,
        finding: &review_desk_store::DeveloperFinding,
        prompted: review_desk_store::PromptedBy,
    ) -> Result<Finding, ApiError> {
        self.with(|store| {
            store.add_finding_from_conversation(review_id, finding, prompted, DECIDING_ACTOR)
        })
    }

    /// Dismiss one suggestion, with the developer's reason when they give one.
    pub fn dismiss_suggestion(
        &self,
        review_id: i64,
        seq: i64,
        suggestion: i64,
        reason: Option<&str>,
    ) -> Result<review_desk_store::SuggestionAnswer, ApiError> {
        self.with(|store| {
            store.dismiss_suggestion(review_id, seq, suggestion, reason, DECIDING_ACTOR)
        })
    }

    /// What the developer made of each suggestion on one review.
    pub fn suggestion_answers(
        &self,
        review_id: i64,
    ) -> Result<Vec<review_desk_store::SuggestionAnswer>, ApiError> {
        self.with(|store| store.suggestion_answers(review_id))
    }

    /// File what is left of the review as one ticket and approve the draft, in one step.
    /// A sign-off: see [`SIGN_OFF_ACTOR`].
    pub fn ticket_rest_and_approve(
        &self,
        review_id: i64,
        note: Option<&str>,
        shown: &DraftShown,
    ) -> Result<TicketedAndApproved, ApiError> {
        self.with(|store| store.ticket_rest_and_approve(review_id, note, SIGN_OFF_ACTOR, shown))
    }

    // -- rules --------------------------------------------------------------------

    /// One rule by id.
    pub fn rule(&self, id: i64) -> Result<Rule, ApiError> {
        self.with(|store| store.find_rule(id))?
            .ok_or_else(|| ApiError::not_found(format!("no rule with id {id}")))
    }

    /// The rules at any of these stages, for one repository or all of them.
    pub fn rules_at_stages(
        &self,
        repo: Option<&str>,
        stages: &[RuleStage],
    ) -> Result<Vec<Rule>, ApiError> {
        self.with(|store| store.list_rules_at_stages(repo, stages))
    }

    /// One rule's counts.
    pub fn rule_counts(&self, rule_id: i64) -> Result<RuleCounts, ApiError> {
        self.with(|store| store.rule_counts(rule_id))
    }

    /// The figures across the top of the Rules screen.
    pub fn rules_summary(
        &self,
        repo: Option<&str>,
        window_days: i64,
    ) -> Result<RulesSummary, ApiError> {
        self.with(|store| store.rules_summary(repo, window_days))
    }

    /// Move a rule to another stage, with the reason it moved.
    pub fn set_rule_stage(
        &self,
        id: i64,
        stage: RuleStage,
        reason: Option<&str>,
    ) -> Result<Rule, ApiError> {
        self.with(|store| store.set_rule_stage(id, stage, reason))
    }

    /// Keep a rule for longer before asking about it again.
    pub fn defer_rule(&self, id: i64, until: Timestamp) -> Result<Rule, ApiError> {
        self.with(|store| store.defer_rule(id, until, None))
    }
}

/// The current time, as the store counts it. Handlers do not read the clock themselves.
pub fn now() -> Timestamp {
    review_desk_store::now()
}
