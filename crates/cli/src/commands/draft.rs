//! `draft put`, `draft show` and `draft posted`.
//!
//! **A draft body is composed, not written as one block.** Since DEV-877 the developer
//! decides on each finding in the dashboard — keep, cut, regrade, rewrite — and the body
//! is assembled from the blocks the session wrote. So `draft put --sections` is how a
//! session writes a draft it wants those decisions to work on; `--file` alone still works
//! and stores the body as one block, which leaves the decisions with nothing to act on and
//! a refusal that says so.
//!
//! **None of this lets the command line decide anything.** Writing the blocks is writing
//! the draft; the decisions are the developer's, through the dashboard's API, and
//! `crates/cli/tests/signoff.rs` scans this crate's source for their names.
//!
//! **There is no `draft approve`, and there will not be one.** Approving a draft is the
//! developer's sign-off and happens in the dashboard — decided on 9 October 2026. The
//! store enforces it rather than this module promising it: `put_draft` accepts only
//! `drafting` and `ready`, so nothing here could approve a draft even by mistake.
//!
//! What a review session does instead is write the draft, then read `draft show` until
//! the status is `approved`, and then post it with `review-desk post` — or, with raw `gh`,
//! post it and report the GitHub review id with `draft posted`.

use std::path::PathBuf;

use clap::Subcommand;
use review_desk_store::{
    Draft, DraftHandover, DraftLint, DraftSectionKind, DraftStatus, DraftThread, DraftVersion,
    NewDraft, NewDraftSection, Store,
};
use serde_json::json;

use crate::error::{CliError, Result};
use crate::input::{read_json, read_text};
use crate::report::Report;

#[derive(Debug, Subcommand)]
pub enum DraftCommand {
    /// Store the review's draft body and mark it ready for the developer.
    ///
    /// The file is the review body as GitHub-flavoured markdown, taken verbatim, or `-`
    /// for standard input. It is not JSON: a review body carries code fences and
    /// quotation marks, and escaping them to get them through a JSON string would be
    /// work for every caller and a chance to mangle what gets posted.
    ///
    /// Refused once the draft is approved or posted. A draft the developer sent back
    /// may be rewritten, which is how it gets back to ready.
    Put {
        /// The review's id.
        #[arg(long, value_name = "ID")]
        review: i64,
        /// The markdown body, or `-` for standard input.
        ///
        /// Optional when `--sections` is given, because the body is then what the blocks
        /// compose to. Given as well, it is checked against the composition and the write
        /// is refused when the two differ by anything but trailing newlines.
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
        /// The blocks the body is composed of, as a JSON array:
        /// `[{"kind":"prose","text":"The approach fits the ticket."},
        /// {"kind":"finding","finding_seq":1,"title":"A retry carries no key",
        /// "text":"The customer receives the event twice."}]`
        ///
        /// A `prose` block is markdown carried through as it is. A `finding` block is a
        /// heading the store composes — `### Blocker · F1 · <title>`, from the finding's
        /// own severity — followed by its text. The store numbers the blocks, refuses a
        /// second block about one finding, and refuses a block about a finding that is
        /// not posted: a fixed, accepted, withdrawn or ticketed finding is not raised as
        /// an open finding, and what the round found about it is prose.
        ///
        /// **`title` is optional on a finding block: the finding owns its title.** Left
        /// out, the heading is composed from the finding's own `title`, falling back to its
        /// `claim` for a finding nobody has titled. Given, it is used as given — which is
        /// what lets a posted heading differ from the one line the code review page's row
        /// carries, and what the developer's `rewrite` in the dashboard relies on.
        #[arg(long, value_name = "PATH")]
        sections: Option<PathBuf>,
        /// What the review-craft lint said about this body, as a JSON document:
        /// `{"passes": true, "visible_words": 118, "word_budget": 150,
        /// "findings_in_body": 3, "findings_expected": 3, "raised_before_on_pr": 0,
        /// "errors": "...", "checked_at": 1760000000}`. Every field is optional.
        #[arg(long, value_name = "PATH")]
        lint: Option<PathBuf>,
        /// Keep the draft at `drafting` instead of marking it ready, for a session
        /// saving work it has not finished. A drafting review does not appear in the
        /// developer's inbox.
        #[arg(long)]
        drafting: bool,
        /// The version of the draft that is the developer's own edit, once you have read it and
        /// taken their changes in.
        ///
        /// Needed after they edited the draft in the dashboard; a refusal names the number.
        /// Every line they added has to be in the new draft, word for word, and what they
        /// removed has to stay out, until they send the draft back. The first draft after that
        /// still names their version, and may change their words, except in a finding they
        /// rewrote.
        #[arg(long = "after-edit", value_name = "VERSION")]
        after_edit: Option<i64>,
        /// The commit of the pull request that you read. Refused when the review is at another
        /// one by now. A review of the developer's own pull request goes out without a sign-off
        /// only when this was given.
        #[arg(long, value_name = "SHA")]
        commit: Option<String>,
    },

    /// Print the draft, its status, and the event chosen once it is approved.
    ///
    /// **This is how a review session learns it may post.** The status is `approved`
    /// and the event says which GitHub review event to post it as. Nothing on the
    /// command line can move a draft to approved; the developer does that in the
    /// dashboard.
    Show {
        /// The review's id.
        #[arg(long, value_name = "ID")]
        review: i64,
        /// An earlier version instead of the draft as it is. `draft versions` lists them.
        #[arg(long, value_name = "VERSION")]
        version: Option<i64>,
    },

    /// List every version the draft has had, oldest first. The last one is the draft as it is.
    ///
    /// Nothing that was in a draft is lost when it is written again. Reading is all a command
    /// does with a version.
    Versions {
        /// The review's id.
        #[arg(long, value_name = "ID")]
        review: i64,
    },

    /// Print the body and the inline threads to post, for a draft the developer approved.
    ///
    /// **This is the raw-`gh` route from Review Desk to a pull request, and it opens only
    /// after the sign-off.** Refused while the draft is drafting, ready or sent back; the
    /// store holds that line, not this command. It posts nothing — `review-desk post` is
    /// the command that writes to GitHub — and what it prints is what raw `gh` would post.
    ///
    /// `body` is the approved body, which is `draft show`'s body: the house style's shape,
    /// composed from the blocks. `threads` is one entry per finding with a line inside the
    /// diff, each with the file and the line it sits on, the side — always `RIGHT`, in the
    /// new file's numbering, because a removed line carries no number in this record — and
    /// the comment as it will post.
    ///
    /// The threads go in the `comments` array of the **same** `pulls/<n>/reviews` call as
    /// the body, because a thread added afterwards creates a second review. The pipeline is
    /// `draft handover --review <id> --json | jq '{commit_id: .review.head_sha, event:
    /// (.draft.event | ascii_upcase), body: .body, comments: [.threads[] | {path, line,
    /// side, body}]}'` into `gh api repos/OWNER/REPO/pulls/<n>/reviews --input -`.
    ///
    /// **Match each comment GitHub gives back by the marker, not by the line.** Every
    /// composed comment ends with an HTML comment naming the finding — `review-desk:F9` —
    /// which GitHub does not draw and does return verbatim in the comment's body. The path
    /// and the line are not a key: a Should and a Nit on one line is ordinary, and pairing
    /// on them links the wrong comment to the wrong finding with nothing to show for it.
    /// `threads[].finding_key` is the same string, for the `review-desk finding link` that
    /// follows.
    Handover {
        /// The review's id.
        #[arg(long, value_name = "ID")]
        review: i64,
    },

    /// Mark an approved draft as posted, naming the GitHub review it became.
    ///
    /// Refused unless the draft is approved. For a session that posted with raw `gh`:
    /// `review-desk post` posts and records in one step, and tags the review it posts.
    /// The review's `github_review_id` is recorded with it.
    Posted {
        /// The review's id.
        #[arg(long, value_name = "ID")]
        review: i64,
        /// The id of the review posted on GitHub.
        #[arg(long = "github-review", value_name = "ID")]
        github_review: String,
    },
}

pub fn run(command: &DraftCommand) -> Result<Report> {
    match command {
        DraftCommand::Put {
            review,
            file,
            sections,
            lint,
            drafting,
            after_edit,
            commit,
        } => {
            if file.is_none() && sections.is_none() {
                return Err(CliError::bad_input(
                    "draft put needs something to write",
                    "a draft is written as the blocks it is composed of, with --sections, \
                     or as one block of markdown, with --file; this had neither",
                ));
            }

            // Every document is read before the database is opened, so a body that cannot
            // be read does not create a database file as a side effect.
            let body = match file {
                Some(path) => read_text(path)?,
                None => String::new(),
            };
            let kinds = DraftSectionKind::valid_values();
            let sections: Option<Vec<NewDraftSection>> = match sections {
                Some(path) => Some(read_json(path, Some(&kinds))?),
                None => None,
            };
            let lint: Option<DraftLint> = match lint {
                // A lint holds no closed set, so there is nothing to name.
                Some(path) => Some(read_json(path, None)?),
                None => None,
            };

            let store = Store::open_default()?;
            let blocks = sections.is_some();
            let written = store.put_draft_written_for(
                *review,
                NewDraft {
                    body,
                    status: if *drafting {
                        DraftStatus::Drafting
                    } else {
                        DraftStatus::Ready
                    },
                    lint,
                    sections,
                },
                *after_edit,
                commit.as_deref(),
            )?;
            let stored = written.draft;
            let held = store.draft_sections(*review)?;

            Ok(Report::new(
                json!({
                    "draft": stored,
                    "sections": held,
                    "came_back": written.came_back,
                    "not_in": written.not_in,
                }),
                format!(
                    "draft of review {} is {} ({} characters, {} {}){}{}",
                    stored.review_id,
                    stored.status,
                    stored.body.len(),
                    held.len(),
                    if blocks { "blocks" } else { "block of prose" },
                    let_through(
                        "the developer had removed these, and they are in it again",
                        &written.came_back
                    ),
                    let_through(
                        "the developer wrote these, and Review Desk writes them another way",
                        &written.not_in
                    )
                ),
            ))
        }

        DraftCommand::Show {
            review,
            version: Some(version),
        } => {
            let kept = Store::open_default()?.draft_version(*review, *version)?;
            Ok(Report::new(
                json!({ "version": kept }),
                version_lines(&kept),
            ))
        }

        DraftCommand::Show {
            review,
            version: None,
        } => {
            let store = Store::open_default()?;
            let draft = store.get_draft(*review)?;
            let edit = store.draft_edit(*review)?;
            let mut plain = show_lines(&draft);
            if let Some(edit) = &edit {
                plain = format!(
                    "the developer edited this draft: version {} is their text\n{plain}",
                    edit.version
                );
            }

            Ok(Report::new(
                json!({ "draft": draft, "user_edit": edit }),
                plain,
            ))
        }

        DraftCommand::Versions { review } => {
            let store = Store::open_default()?;
            store.get_draft(*review)?;
            let kept = store.draft_versions(*review)?;
            let plain = kept
                .iter()
                .map(|one| {
                    format!(
                        "version {} · {} · {} · {} characters",
                        one.version,
                        one.written_by.map_or("not recorded", |by| by.as_str()),
                        one.written_at,
                        one.body.len()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            Ok(Report::new(json!({ "versions": kept }), plain))
        }

        DraftCommand::Handover { review } => {
            let store = Store::open_default()?;
            let handover = store.draft_handover(*review)?;

            Ok(Report::new(
                json!({
                    // The review's own fields the posting call needs, and not the whole
                    // record: a hand-over is read by a shell pipeline, and what it names is
                    // what `gh` is about to be given.
                    "review": {
                        "id": handover.review.id,
                        "repo": handover.review.repo,
                        "pr": handover.review.pr,
                        "head_sha": handover.review.head_sha,
                    },
                    "draft": {
                        "status": handover.draft.status,
                        "event": handover.draft.event,
                        "approved_at": handover.draft.approved_at,
                    },
                    "body": handover.draft.body,
                    "threads": handover.threads,
                }),
                handover_lines(&handover),
            ))
        }

        DraftCommand::Posted {
            review,
            github_review,
        } => {
            let store = Store::open_default()?;
            let posted = store.post_draft(*review, github_review)?;

            Ok(Report::new(
                json!({ "draft": posted }),
                format!(
                    "draft of review {} is posted as GitHub review {}",
                    posted.review_id, github_review
                ),
            ))
        }
    }
}

/// Lines of the developer's edit that a new draft was accepted without.
fn let_through(what: &str, lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    format!("\n{what}: {}", lines.join(" · "))
}

/// A version as it was: the body, then the text of each finding, which may be a comment on the
/// code and not in the body.
fn version_lines(kept: &DraftVersion) -> String {
    let mut out = format!(
        "version {} of the draft of review {}\n\n{}",
        kept.version, kept.review_id, kept.body
    );
    for block in &kept.sections {
        if let Some(seq) = block.finding_seq {
            out.push_str(&format!(
                "\nF{seq} · {}{}\n{}\n",
                block.title.as_deref().unwrap_or_default(),
                if block.posted {
                    ""
                } else {
                    " (not in this draft)"
                },
                block.text
            ));
        }
    }
    out
}

/// The draft as a person, or a session polling for an approval, reads it.
///
/// The status line comes first and the body after a blank line, so that a caller can
/// read the first line and stop. Times are the integers the store holds, for the reason
/// `review show` gives: formatting belongs to whatever displays a record.
fn show_lines(draft: &Draft) -> String {
    let mut lines = vec![format!(
        "draft of review {}: {}",
        draft.review_id, draft.status
    )];

    match (&draft.event, draft.approved_at) {
        (Some(event), Some(at)) => lines.push(format!("  post as: {event} (approved at {at})")),
        (Some(event), None) if draft.self_review => {
            lines.push(format!(
                "  posted as: {event} (a self-review, without a sign-off)"
            ));
        }
        // The database refuses an approved draft with no event, so this says what is
        // true rather than unwrapping something that cannot be absent.
        _ => lines.push("  post as: not approved yet".to_string()),
    }

    if let Some(note) = &draft.sent_back_note {
        lines.push(format!("  sent back: {note}"));
    }
    if let Some(at) = draft.posted_at {
        lines.push(format!("  posted at: {at}"));
    }
    if !draft.lint.is_empty() {
        lines.push(format!("  lint: {}", lint_line(&draft.lint)));
    }

    lines.push(String::new());
    lines.push(draft.body.clone());
    lines.join("\n")
}

/// The hand-over as a person reads it: where it goes, what sits on which line, then the
/// body.
///
/// The threads first and the body last, for the reason `show_lines` puts the status first:
/// the body is long, and what a reader is checking here is that each comment is on the line
/// they expect. The JSON is what a session pipes into `gh`.
fn handover_lines(handover: &DraftHandover) -> String {
    let mut lines = vec![format!(
        "draft of review {} is {}: post on {}#{} at {} as {}",
        handover.review.id,
        handover.draft.status,
        handover.review.repo,
        handover.review.pr,
        handover.review.head_sha,
        handover
            .draft
            .event
            .map(|event| event.to_string())
            .unwrap_or_else(|| "no event".to_string()),
    )];

    if handover.threads.is_empty() {
        lines.push("  no thread: no finding in this draft has a line inside the diff".to_string());
    }

    // **Said once where it is true of every thread**, which is the rule `DraftThreads.vue`
    // follows for the same sentence and for the same reason: nothing backfills the column,
    // so until sessions record it every finding on a record has none — and the per-thread
    // version would print this nine times under a real-length review, burying the lines a
    // reader came for. A draft where only some are missing keeps it per thread, because
    // there the absence is about that one anchor rather than about the review.
    let none_recorded = !handover.threads.is_empty()
        && handover
            .threads
            .iter()
            .all(|thread| measured_on(thread).is_none());
    if none_recorded {
        lines.push("  none of these records which commit its line was measured on".to_string());
    }

    for thread in &handover.threads {
        // **And which commit that line was counted on, where it is not this head.** The
        // line a reader is checking here is a number, and a number is an address only
        // against a commit: a carried finding keeps the earlier round's numbering, and
        // since DEV-962 this head moves under findings nobody has re-read. Said only when
        // it differs, because on the ordinary round it is the head on the line above and
        // repeating it on every thread would bury the one that does not match.
        let measured = match measured_on(thread) {
            Some(sha) if !same_commit(sha, &handover.review.head_sha) => {
                format!(" — measured at {sha}")
            }
            Some(_) => String::new(),
            None if none_recorded => String::new(),
            None => " — the commit it was measured on was not recorded".to_string(),
        };
        lines.push(format!(
            "  F{} {} on {}:{} ({}){}",
            thread.finding_seq, thread.severity, thread.path, thread.line, thread.side, measured
        ));
    }

    lines.push(String::new());
    lines.push(handover.draft.body.clone());
    lines.join("\n")
}

/// The commit a thread's line was measured on, with blank read as absent.
///
/// **Blank counts as absent, which is `code_link`'s rule for the same value** — "a column
/// is not a promise about every row in it" — and the rule `measuredElsewhere` follows in
/// the dashboard. Nothing can write one today, because `commit_sha_for` maps an empty
/// commit to none on the way in; what this stops is a blank both defeating the
/// once-per-list sentence and falling through to `— measured at ` with nothing after it,
/// which is the rendering this change removed from the web side.
///
/// A free function rather than a closure, so it can hand back a borrow: the two callers
/// only read it, and a closure that returned `Option<&str>` could not be written without
/// naming a lifetime the inference will not supply.
fn measured_on(thread: &DraftThread) -> Option<&str> {
    thread.line_sha.as_deref().filter(|sha| !sha.is_empty())
}

/// Whether two commits are the same one, when either may be abbreviated.
///
/// **A prefix match and not an equality, because the record holds both lengths.** A head
/// is "full or abbreviated" by the contract's own words and `open_round` checks only that
/// it is not empty, while a finding's commit is 7 to 40 characters — so the same commit
/// reaches here written two ways, and `==` would report a move that never happened. The
/// comparison is on the shorter of the two, which is what `git` itself does with an
/// abbreviation.
///
/// Two different commits sharing a seven-character prefix read as one. That is the same
/// bargain every abbreviated sha in this tool makes, and the alternative — calling two
/// spellings of one commit a difference — is the error a reader cannot check.
///
/// **`sameCommit` in `web/app/utils/findings.ts` is this rule again, and two is the right
/// number.** It is the same boundary `links.ts` describes for `is_repo_name`: the
/// dashboard draws the same sentence from the same two fields and cannot call into this
/// binary, so the rule is stated once on each side rather than once and assumed.
fn same_commit(one: &str, two: &str) -> bool {
    let shortest = one.len().min(two.len());
    // **Blank matches nothing, including another blank.** Without this the comparison is
    // over zero characters and answers `true`, so a review whose `head_sha` is the empty
    // string — storable until DEV-936, which is the population `code_link` defends
    // against by name — would have every thread reported as measured on the head. That is
    // the one direction this must not get wrong: it would tell the posting session an
    // anchor is current where the record cannot say so.
    if shortest == 0 {
        return false;
    }
    one.get(..shortest)
        .zip(two.get(..shortest))
        .is_some_and(|(one, two)| one.eq_ignore_ascii_case(two))
}

/// `passes, 118 of 150 words, 3 of 3 findings, 0 raised before`, leaving out whatever
/// the lint did not report.
fn lint_line(lint: &DraftLint) -> String {
    let mut parts = Vec::new();
    if let Some(passes) = lint.passes {
        parts.push(if passes { "passes" } else { "fails" }.to_string());
    }
    if let (Some(words), Some(budget)) = (lint.visible_words, lint.word_budget) {
        parts.push(format!("{words} of {budget} words"));
    }
    if let (Some(in_body), Some(expected)) = (lint.findings_in_body, lint.findings_expected) {
        parts.push(format!("{in_body} of {expected} findings"));
    }
    if let Some(before) = lint.raised_before_on_pr {
        parts.push(format!("{before} raised before on this pull request"));
    }
    if let Some(errors) = &lint.errors {
        parts.push(format!("errors: {errors}"));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::same_commit;

    /// **A head and a measured commit are the same commit written at two lengths.**
    ///
    /// The contract calls a head "full or abbreviated" and a finding's commit is 7 to 40
    /// characters, so an equality here would report a move that never happened and put a
    /// notice under every thread.
    #[test]
    fn two_spellings_of_one_commit_are_one_commit() {
        assert!(same_commit(
            "d41c8e2",
            "d41c8e2f6b1904a7c3e8d2b5f0a9c1e4d7b63a28"
        ));
        assert!(same_commit("D41C8E2", "d41c8e2"));
        assert!(!same_commit("d41c8e2", "a1b2c3d"));
    }

    /// **A blank commit matches nothing, including another blank.**
    ///
    /// Without the guard the comparison runs over zero characters and answers yes, so a
    /// review whose `head_sha` is the empty string — storable until DEV-936, and the
    /// population `code_link` defends against by name — would have every thread reported
    /// as measured on the head. That is the one direction this must not get wrong: it
    /// tells the posting session an anchor is current where the record cannot say so.
    /// `sameCommit` in `web/app/utils/findings.ts` has the same guard, and the two were
    /// out of step until a review of this branch.
    #[test]
    fn a_blank_commit_is_not_the_same_as_anything() {
        assert!(!same_commit("", "d41c8e2"));
        assert!(!same_commit("d41c8e2", ""));
        assert!(!same_commit("", ""));
    }
}
