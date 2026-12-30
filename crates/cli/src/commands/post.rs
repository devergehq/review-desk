//! `review-desk post`: the session posts the approved review through Review Desk — DEV-1347.
//!
//! **This is the first command that writes to GitHub**, and it writes one thing: the review
//! the developer approved in the dashboard, as one `POST pulls/<n>/reviews` through the
//! developer's own `gh` login. Review Desk stores no GitHub token.
//!
//! In order, and each step only if the one before it held:
//!
//! 1. The store rebuilds what was approved and refuses — posting nothing — unless the draft
//!    is approved and is still the draft that was approved. It refuses too while an earlier
//!    attempt is in flight.
//! 2. It commits a `pending` row holding the salt, the approval statement and the tag.
//! 3. It uploads the screenshots, asks GitHub at which commit the pull request is, and looks
//!    once more whether the approval still stands. Each of them can end the attempt, and
//!    nothing was sent then (DEV-2072). For a self-review the look comes before the upload as
//!    well, and its screenshots are taken back when it does not go out (DEV-2124).
//! 4. This sends the body, **with the tag already at its end**, the threads, the event and
//!    `commit_id` pinned to the reviewed head, in one call.
//! 5. The answer is recorded: `posted` with the GitHub review's id, which marks the draft
//!    posted in the same transaction if it is still the one that was sent, or `failed` when GitHub certainly created nothing.
//!    Any other outcome stays `pending`, and the next `post` looks for that attempt's tag on
//!    the pull request before it sends anything.
//!
//! **The agent tool `review_post` goes through [`post`] as well** (DEV-2072), so what the
//! command refuses the tool refuses. The tool brings no go-ahead line and no time: the
//! approval on the page is the go-ahead, and what an agent says about one proves nothing.
//!
//! **A review of the user's own pull request needs no sign-off** (DEV-2124), because it is
//! feedback to themselves and GitHub takes nothing but a comment there. GitHub alone says that
//! it is one: the account that `gh` posts as opened the pull request. That is asked before the
//! attempt and once more directly before the send, and any doubt means somebody else's. No
//! argument, and nothing that is stored, can say it. **Where Macs are joined, one that may not
//! sign off cannot post it like this either**: it posts what the user signed off and nothing else.
//!
//! **It signs nothing off.** The draft was approved in the dashboard before this ran, and
//! `crates/cli/tests/signoff.rs` still holds that line over this file.
//!
//! **`draft handover` and `draft posted` still work**, so a session can still post with raw
//! `gh`. A review posted that way carries no tag, and reads as posted without going through
//! Review Desk.

use std::path::PathBuf;

use clap::Args;
use review_desk_harvest::gh::{Gh, POST_DEADLINE};
use review_desk_harvest::{GitHub, HarvestError};
use review_desk_server::allele::GoAhead;
use review_desk_server::Allele;
use review_desk_store::{
    same_commit, tag, Caller, DraftStatus, HeadUpdateKind, PendingPost, PostBasis, PostRequest,
    PostedTag, Review, Store, StoreError,
};
use serde_json::json;

use crate::assets::Committed;
use crate::error::{CliError, Result};
use crate::input::read_text;
use crate::report::Report;

#[derive(Debug, Args)]
pub struct PostArgs {
    /// The review's id.
    #[arg(value_name = "REVIEW")]
    review: i64,

    /// The id of the session posting it — the Allele session the developer said go ahead in.
    #[arg(long, value_name = "ID")]
    session: String,

    /// When the developer said go ahead, in Unix seconds. Leave it out for a review of their
    /// own pull request, which needs no go-ahead.
    #[arg(long = "go-ahead-at", value_name = "TS")]
    go_ahead_at: Option<i64>,

    /// A file holding the line the developer typed to say go ahead, or `-` for standard
    /// input. Kept in the record and never posted: the tag carries only a salted HMAC of it.
    #[arg(long = "go-ahead-file", value_name = "PATH")]
    go_ahead_file: Option<PathBuf>,
}

/// How old a `pending` attempt has to be before `post` goes and looks for it on the pull
/// request, in seconds.
///
/// **Younger than this, it may still be in flight** in another process, and a lookup that
/// missed it would mark a live call failed and let a second one start. So an attempt older than
/// this must have finished one way or the other, also when the process that made it was killed:
/// nothing is sent after [`SEND_UNTIL`], and `gh` has a keeper of its own that sees to it.
const RECONCILE_AFTER: i64 = 120;

/// How old an attempt may be when its `gh` is killed at the latest, in seconds.
const SEND_UNTIL: i64 = 110;

/// How old it may be when `gh` starts, so that `gh` has all of its [`POST_DEADLINE`]. The
/// screenshots are uploaded before that, which can take any time.
const START_UNTIL: i64 = SEND_UNTIL - POST_DEADLINE.as_secs() as i64;
const _: () = assert!(SEND_UNTIL < RECONCILE_AFTER && START_UNTIL >= 30);

/// What a session brings along when it posts.
pub(crate) struct Brought {
    /// The session posting.
    pub session: String,
    /// The line the developer typed to say go ahead, if the session has it.
    pub line: Option<String>,
    /// When they typed it.
    pub at: Option<i64>,
}

/// A review that is on GitHub.
pub(crate) struct Done {
    pub posted: PostedTag,
    /// What was sent, or `None` when an earlier attempt turned out to be up already.
    pub sent: Option<Sent>,
}

/// What this call sent to GitHub.
pub(crate) struct Sent {
    pub tag: String,
    pub basis_because: String,
    pub screenshots: Committed,
}

pub fn run(args: &PostArgs) -> Result<Report> {
    // First, before anything is read or an attempt is recorded.
    if review_desk_store::safe_mode() {
        return Err(HarvestError::SafeMode.into());
    }

    // Read before the database is opened, as every command does.
    let line = match &args.go_ahead_file {
        Some(path) => Some(read_text(path)?),
        None => None,
    };

    let store = Store::open_default()?;
    let done = post(
        &store,
        args.review,
        Brought {
            session: args.session.clone(),
            line,
            at: args.go_ahead_at,
        },
    )?;
    let review = store.get_review(args.review)?;
    let posted = done.posted;
    let github_review_id = posted.github_review_id.clone().unwrap_or_default();

    Ok(match done.sent {
        None => Report::new(
            json!({ "posted": posted, "reconciled": true }),
            format!(
                "review {} was already up on {}#{} as GitHub review {}, from an earlier \
                 attempt; nothing was sent",
                posted.review_id, review.repo, review.pr, github_review_id
            ),
        ),
        Some(sent) => Report::new(
            json!({
                "posted": posted,
                "tag": sent.tag,
                "basis_because": sent.basis_because,
                "screenshots": sent.screenshots,
            }),
            format!(
                "review {} is posted on {}#{} as GitHub review {} (basis {}: {})",
                posted.review_id,
                review.repo,
                review.pr,
                github_review_id,
                posted.basis,
                sent.basis_because,
            ),
        ),
    })
}

/// Post the draft of review `id`, approved or a self-review: the one way to GitHub, for the
/// command and for the agent tool.
pub(crate) fn post(store: &Store, id: i64, brought: Brought) -> Result<Done> {
    // Here as well as in the callers, so that one added later cannot get past it.
    if review_desk_store::safe_mode() {
        return Err(HarvestError::SafeMode.into());
    }
    let Brought { session, line, at } = brought;
    let review = store.get_review(id)?;

    // **The basis falls toward the weaker label.** `typed` only when there is a line, the
    // session posting is the session the review is linked to, and Allele says without
    // qualification that the developer typed that line there.
    //
    // **Allele is asked at its own socket and nowhere else.** No flag and no `HOME` can point
    // this at another one: the session whose word is being checked would be choosing who
    // checks it. `own_socket` reads the passwd entry, and `verify_go_ahead` also refuses a
    // socket that is not the owner's alone (0600).
    //
    // **Where Macs are joined, Millryte asks the Mac that the session is on.** The post has to
    // come from that Mac too, and a yes from one that may not sign off is no go-ahead of the
    // developer's: whatever is typed there counts as the weaker label.
    let caller = Caller::of_this_command(None)?;
    let mac = store.session_mac(id)?;
    let allele = match &caller.mac {
        Some(_) => Allele::millryte_socket().map_or_else(Allele::none, Allele::across_macs),
        None => Allele::own_socket().map_or_else(Allele::none, Allele::at),
    };
    let elsewhere = caller
        .mac
        .as_ref()
        .is_some_and(|calling| mac.as_ref().map(|mac| &mac.id) != Some(&calling.id));
    let (basis, basis_because) = match line.as_deref().map(str::trim) {
        None | Some("") => (PostBasis::Desk, "no go-ahead line was given".to_string()),
        Some(_) if review.session_id.as_deref() != Some(session.trim()) => (
            PostBasis::Desk,
            "the session posting is not the session this review is linked to".to_string(),
        ),
        Some(_) if elsewhere => (
            PostBasis::Desk,
            "the session this review is linked to is on another Mac than this one".to_string(),
        ),
        Some(_) if !caller.may_sign_off() => (
            PostBasis::Desk,
            "the Mac this was typed on may not sign off".to_string(),
        ),
        Some(text) => match allele.verify_go_ahead(&session, mac.as_ref(), text, at) {
            GoAhead::Typed => (PostBasis::Typed, "Allele saw it typed".to_string()),
            GoAhead::Unconfirmed(why) => (PostBasis::Desk, why),
        },
    };

    let gh = Gh::new();

    // **An attempt whose outcome is unknown is settled before another is made.** It may be
    // up: look on the pull request for a review carrying its tag. Found, it is recorded as
    // posted and nothing is sent; not found, it is marked failed and this post goes ahead.
    // An attempt younger than [`RECONCILE_AFTER`] is left alone, and the store refuses.
    if let Some(earlier) = store.pending_post(id)? {
        if review_desk_store::now() - earlier.created_at >= RECONCILE_AFTER {
            let reviews = gh.review_bodies(&review.repo, review.pr)?;
            let found = reviews.into_iter().find(|(_, body)| {
                tag::parse(body).is_ok_and(|tag| {
                    tag.is_some_and(|tag| tag.statement_hmac == earlier.statement_hmac)
                })
            });
            match found {
                Some((github_review_id, _)) => {
                    let posted = record(store, &review, earlier.id, &github_review_id)?;
                    // Its approval ended meanwhile, and what is approved now is not up.
                    store.refuse_if_older_on_github(id, "posting its draft")?;
                    return Ok(Done { posted, sent: None });
                }
                None => {
                    store.fail_post(
                        earlier.id,
                        "not on the pull request when the next post looked for it",
                    )?;
                }
            }
        }
    }

    // **Asked only of a draft that could go out.** Whatever else it is, the store refuses it.
    let status = store.find_draft(id)?.map(|draft| draft.status);
    let own = match status {
        // **A Mac that may not sign off sends only what the user signed off**, also on their own
        // pull request. GitHub is not asked, and the store is told that it is somebody else's:
        // so an approval that is taken off in this moment does not turn it into a self-review.
        _ if !caller.may_sign_off() => {
            if status == Some(DraftStatus::Ready) {
                // What is up already, or may be, is told first.
                store.refuse_if_sent(id)?;
                return Err(CliError::NotSignedOff);
            }
            false
        }
        Some(DraftStatus::Ready | DraftStatus::Approved) => {
            match gh.whose(&review.repo, review.pr) {
                Ok(whose) => whose.is_own(),
                // An approved draft goes out as anybody's does.
                Err(_) if status == Some(DraftStatus::Approved) => false,
                Err(error) => {
                    // What is up already, or may be, is told first.
                    store.refuse_if_sent(id)?;
                    return Err(match error {
                        // Only the developer can repair these, so they have to hear it.
                        HarvestError::GhMissing | HarvestError::GhNotAuthenticated => error.into(),
                        error => CliError::WhoseUnknown {
                            why: error.to_string(),
                        },
                    });
                }
            }
        }
        _ => false,
    };

    // Not left out: a run that names a file outside its folder is not to be trusted with the
    // rest of its pictures either, and the developer has to hear why nothing went out. So any
    // cited one stops it, also one that this draft would not have sent.
    if let Some(shot) = store.posted_shots(id)?.iter().find(|shot| shot.leads_out) {
        return Err(CliError::Assets {
            detail: format!(
                "{0} does not name a file in its evidence run's folder: {1}. Record the run \
                 with its own picture, or stop citing {0}",
                shot.id, shot.file
            ),
        });
    }

    let pending = store.begin_post(
        id,
        &PostRequest {
            session_id: session,
            go_ahead_line: line,
            go_ahead_at: at,
            basis,
            own_pull_request: own,
        },
    )?;

    // **The screenshots go up now, and only now** (DEV-1554): the store has just checked
    // that this is the draft the developer signed off, and GitHub has not been sent
    // anything. The addresses are the ones in that draft. A commit or a push that fails
    // stops here, and the attempt is marked failed: GitHub certainly created nothing.
    let shots: Vec<_> = store
        .posted_shots(id)?
        .into_iter()
        // A shot with a page is linked there, and its repository takes no images.
        .filter(|shot| {
            shot.attached() && shot.page_url.is_none() && pending.body_carries(&shot.raw_url)
        })
        .collect();
    let self_review = store.get_posted_tag(pending.tag_id)?.basis == PostBasis::SelfReview;
    if self_review && !shots.is_empty() {
        // Nobody signed these off, so none goes up before everything else has been looked at.
        last_look(store, &gh, id, &pending, own)
            .map_err(|stopped| settle(store, &pending, None, stopped))?;
    }
    let screenshots = match crate::assets::commit(&pending.review.repo, pending.review.pr, &shots) {
        Ok(screenshots) => screenshots,
        Err(error) => {
            store.fail_post(pending.tag_id, &error.to_string())?;
            return Err(error);
        }
    };

    let to_take_back = self_review.then_some(&screenshots);
    let posted = last_look(store, &gh, id, &pending, own)
        .and_then(|made| send(store, &gh, id, &pending, self_review, made))
        .map_err(|stopped| settle(store, &pending, to_take_back, stopped))?;

    let basis_because = match self_review {
        true => "the user's own pull request, posted without a sign-off".to_string(),
        false => basis_because,
    };
    Ok(Done {
        posted,
        sent: Some(Sent {
            tag: pending.tag,
            basis_because,
            screenshots,
        }),
    })
}

/// The last look before anything goes out, and when the attempt was made. When it stops
/// here, nothing was sent.
fn last_look(
    store: &Store,
    gh: &Gh,
    id: i64,
    pending: &PendingPost,
    own: bool,
) -> std::result::Result<i64, Stopped> {
    // Asked of the record: another post may have taken this attempt for dead meanwhile.
    let attempt = store
        .pending_post(id)?
        .filter(|attempt| attempt.id == pending.tag_id)
        .ok_or(CliError::TooLate)
        .map_err(Stopped::as_it_is)?;
    let made = attempt.created_at;
    let stopped = |error: CliError| Err(Stopped::nothing_sent(error));
    if review_desk_store::now() - made > START_UNTIL {
        return stopped(CliError::TooLate);
    }

    // **As late as possible, and in this order:** the commit at GitHub, whether the approval
    // still stands, the time. Nothing that can wait comes after them.
    let self_review = attempt.basis == PostBasis::SelfReview;
    let at_github = if own {
        // One answer for both: at which commit it is, and that it is still the user's own.
        gh.whose(&pending.review.repo, pending.review.pr)
            .map(|whose| (whose.is_own(), whose.head_sha))
    } else {
        gh.pull_request(&pending.review.repo, pending.review.pr)
            .map(|at_github| (true, at_github.head_sha))
    };
    let head = match at_github {
        Ok((false, _)) => return stopped(CliError::NotOwnAnyMore),
        Ok((_, head_sha)) if !head_sha.trim().is_empty() => head_sha,
        Ok(_) => return stopped(CliError::HeadUnknown),
        // Only the developer can repair these, so they have to hear it.
        Err(error @ (HarvestError::GhMissing | HarvestError::GhNotAuthenticated)) => {
            return stopped(error.into())
        }
        Err(error) => {
            let why = format!("{}: {error}", CliError::HeadUnknown);
            return Err(Stopped {
                error: CliError::HeadUnknown.into(),
                failure: Some(why),
            });
        }
    };
    match is_the_approved_commit(store, &pending.review, &head) {
        Ok(true) => {}
        Ok(false) => {
            let elsewhere = |error: CliError| {
                Err(Stopped {
                    error: error.into(),
                    failure: Some("the pull request is at another commit".to_string()),
                })
            };
            // What a harvest does with a new commit, and the page has promised it: the round
            // moves on and its sign-off is taken off.
            store.open_review(&pending.review.repo, pending.review.pr, &head)?;
            if self_review {
                return elsewhere(StoreError::SelfReviewStopped {
                    review_id: id,
                    why:
                        "the pull request has a new commit. Look at it, then write the draft again"
                            .to_string(),
                }
                .into());
            }
            return elsewhere(match store.get_draft(id)?.status {
                DraftStatus::Approved => CliError::ApprovedAnew,
                found => StoreError::DraftStatus {
                    review_id: id,
                    found,
                    wanted: "a draft approved for the commit that the pull request is at. It \
                             has a new commit, so the sign-off was taken off and nothing was \
                             posted",
                }
                .into(),
            });
        }
        Err(error) => return stopped(error),
    }
    match store.still_approved(&attempt) {
        Ok(true) => {}
        Ok(false) => return stopped(CliError::ApprovedAnew),
        Err(error) => return stopped(error.into()),
    }
    // Asked again: GitHub can have taken any time to answer.
    let made = store
        .pending_post(id)?
        .filter(|still| still.id == attempt.id)
        .ok_or(CliError::HeadUnknown)
        .map_err(Stopped::as_it_is)?
        .created_at;
    if review_desk_store::now() - made > START_UNTIL {
        return stopped(CliError::HeadUnknown);
    }
    Ok(made)
}

/// The one call that sends the review, and the record of its answer.
fn send(
    store: &Store,
    gh: &Gh,
    id: i64,
    pending: &PendingPost,
    self_review: bool,
    made: i64,
) -> std::result::Result<PostedTag, Stopped> {
    let payload = json!({
        "commit_id": pending.review.head_sha,
        "event": pending.event.as_str().to_ascii_uppercase(),
        "body": pending.body,
        "comments": pending
            .threads
            .iter()
            .map(|thread| json!({
                "path": thread.path,
                "line": thread.line,
                "side": thread.side,
                "body": thread.body,
            }))
            .collect::<Vec<_>>(),
    });

    match gh.post_review(
        &pending.review.repo,
        pending.review.pr,
        &payload.to_string(),
        made + SEND_UNTIL,
    ) {
        Ok(github_review_id) => {
            let posted = record(store, &pending.review, pending.tag_id, &github_review_id)
                .map_err(Stopped::as_it_is)?;
            // GitHub has it, so no failure below may say that nothing was posted.
            let link = review_link(&pending.review, &github_review_id);
            let draft = store.get_draft(id).map_err(|error| {
                Stopped::as_it_is(CliError::NotRecorded {
                    link: link.clone(),
                    detail: error.to_string(),
                })
            })?;
            if draft.status != DraftStatus::Posted && self_review {
                return Err(Stopped::as_it_is(CliError::ChangedMeanwhile {
                    link,
                    by_a_commit: store.get_review(id).is_ok_and(|review| {
                        !same_commit(&review.head_sha, &pending.review.head_sha)
                    }),
                }));
            }
            if draft.status != DraftStatus::Posted {
                return Err(Stopped::as_it_is(CliError::ApprovalEnded {
                    link,
                    by_a_commit: draft.signoff_withdrawn_at.is_some_and(|at| at >= made),
                }));
            }
            Ok(posted)
        }
        // **Only a call GitHub certainly refused is `failed`.** A 4xx, or `gh` missing or
        // logged out: nothing was created, and a retry is safe.
        Err(error) if error.certainly_not_sent() => Err(Stopped::nothing_sent(error.into())),
        // **Anything else may have created the review** — a 5xx, a timeout, an answer that
        // could not be read. The attempt stays `pending`, and the next post looks for it on
        // the pull request before it sends anything.
        Err(error) => Err(Stopped::as_it_is(error.into())),
    }
}

/// Why an attempt ended without a review that is up and recorded.
struct Stopped {
    /// In a box, because an error is large and this is handed on at each step.
    error: Box<CliError>,
    /// What the record says of the attempt, when GitHub certainly has nothing of it. `None` when
    /// the review is up or may be, and when the attempt is not ours to end.
    failure: Option<String>,
}

impl Stopped {
    fn nothing_sent(error: CliError) -> Self {
        Stopped {
            failure: Some(error.to_string()),
            error: error.into(),
        }
    }

    fn as_it_is(error: CliError) -> Self {
        Stopped {
            error: error.into(),
            failure: None,
        }
    }
}

impl From<StoreError> for Stopped {
    fn from(error: StoreError) -> Self {
        Stopped::as_it_is(error.into())
    }
}

/// End a stopped attempt: take the screenshots off the branch again, if they are of a
/// self-review, and only then mark it failed.
///
/// **In that order**, because a failed attempt lets another agent post. It would find the
/// screenshots up, send its review, and then lose them here.
fn settle(
    store: &Store,
    pending: &PendingPost,
    to_take_back: Option<&Committed>,
    Stopped { error, failure }: Stopped,
) -> CliError {
    // The review is on GitHub or may be, and needs its screenshots.
    let Some(failure) = failure else {
        return *error;
    };
    let left = to_take_back.and_then(|screenshots| {
        crate::assets::take_back(&pending.review.repo, pending.review.pr, screenshots).err()
    });
    if let Err(error) = store.fail_post(pending.tag_id, &failure) {
        return error.into();
    }
    match left {
        None => *error,
        Some(left) => CliError::PicturesLeft {
            why: error.to_string(),
            detail: match left {
                CliError::Assets { detail } => detail,
                other => other.to_string(),
            },
        },
    }
}

/// Record the review that GitHub has. **A failure says that it is there**, because the caller
/// must neither send it again nor hear that nothing was posted.
fn record(
    store: &Store,
    review: &Review,
    attempt: i64,
    github_review_id: &str,
) -> Result<PostedTag> {
    store
        .finish_post(attempt, github_review_id)
        .map_err(|error| CliError::NotRecorded {
            link: review_link(review, github_review_id),
            detail: error.to_string(),
        })
}

/// Where a review is on GitHub.
pub(crate) fn review_link(review: &Review, github_review_id: &str) -> String {
    format!(
        "https://github.com/{}/pull/{}#pullrequestreview-{github_review_id}",
        review.repo, review.pr
    )
}

/// Whether the commit GitHub names is the approved one, or the newest commit that is recorded
/// to have only brought the base branch in, which keeps a sign-off.
fn is_the_approved_commit(store: &Store, review: &Review, at_github: &str) -> Result<bool> {
    if same_commit(at_github, &review.head_sha) {
        return Ok(true);
    }
    let updates = store.head_updates(review.id)?.updates;
    let newest = updates
        .iter()
        .rev()
        .find(|update| update.kind == HeadUpdateKind::BaseOnly);
    Ok(newest.is_some_and(|update| {
        same_commit(&update.from_sha, &review.head_sha) && same_commit(&update.to_sha, at_github)
    }))
}
