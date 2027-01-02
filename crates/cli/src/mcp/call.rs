//! What each tool does: the same functions as the commands, with lists.

use review_desk_store::{
    Caller, DecidedBy, DiffAtHead, Disposition, DraftLint, DraftStatus, Finding, FindingCarry,
    NewBrief, NewDraft, NewDraftSection, NewFinding, NewLayerFact, PostBasis, Review, ReviewFacts,
    ReviewLayerName, ReviewLayerState, ReviewLinks, RoundStatus, SessionReply, Store, StoreError,
    WorkFilter, WorkItem,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use super::{check, tools};
use crate::commands::{finding, layer, message, post, review, rules, work};
use crate::error::{CliError, Result};
use crate::report::clipped;

/// The most characters in one answer. Claude Code puts one above 50,000 in a file.
const MOST: usize = 48_000;

/// What an empty list leaves out, which the list alone does not say.
const LEFT_OUT: &str = "Reviews that wait for the user are not listed, and one of them can hold \
a question for you: see the `messages` part of review_read. With `repo` and `pr` you get every \
round of one pull request.";

/// Do what a tool was called for. The error is the text the session reads.
pub(super) fn call(name: &str, given: &Value) -> std::result::Result<String, String> {
    let given = check::fitting(name, given)?;
    // Its own way out: what matters after a refusal is whether something is on GitHub.
    if name == "review_post" {
        return posted(&given);
    }
    done(name, &given).map_err(|error| {
        let said = for_a_tool(&error);
        if error.is_refusal() {
            format!("{said}. Nothing was recorded.")
        } else {
            format!("Review Desk could not do this: {said}")
        }
    })
}

fn for_a_tool(error: &CliError) -> String {
    match error {
        CliError::Store(error) => error.for_a_tool(),
        other => other.to_string(),
    }
}

fn done(name: &str, given: &Value) -> Result<String> {
    let store = Store::open_default()?;
    let answer = match name {
        "review_find" => find(&store, given)?,
        "review_search" => finding::search(
            &store,
            text(given, "words"),
            text(given, "repo"),
            given["rule"].as_str(),
        )?
        .into_document(),
        "review_open" => open(&store, given)?,
        "review_read" => read(&store, given)?,
        "review_brief" => brief(&store, given)?,
        "review_progress" => progress(&store, given)?,
        "review_findings" => findings(&store, given)?,
        "review_draft" => draft(&store, given)?,
        "review_message" => reply(&store, given)?,
        _ => unreachable!("`check::fitting` knows every tool, and `call` posts"),
    };
    let start = given["from"].as_u64().unwrap_or(0) as usize;
    Ok(fitting(&answer.to_string(), start))
}

/// The answer, or as much of it as fits, with where the rest begins.
pub(super) fn fitting(answer: &str, start: usize) -> String {
    let length = answer.chars().count();
    if start == 0 && length <= MOST {
        return answer.to_string();
    }
    let start = start.min(length);
    let end = (start + MOST).min(length);
    let part: String = answer.chars().skip(start).take(MOST).collect();
    let rest = if end < length {
        format!("Read on with `from`: {end}.")
    } else {
        "This is the end.".to_string()
    };
    format!("Characters {start} to {end} of {length}. {rest}\n{part}")
}

// -- the arguments, which `check` has looked at ------------------------------------

fn text(given: &Value, name: &str) -> Option<String> {
    given[name].as_str().map(str::to_string)
}

fn number(given: &Value, name: &str) -> Result<i64> {
    given[name]
        .as_i64()
        .ok_or_else(|| CliError::bad_input(name, "it is needed, as a number"))
}

fn items(given: &Value, name: &str) -> Vec<Value> {
    given[name].as_array().cloned().unwrap_or_default()
}

fn read_as<T: DeserializeOwned>(given: Value, place: &str) -> Result<T> {
    serde_json::from_value(given).map_err(|error| CliError::bad_input(place, error))
}

/// Say which item of a list an error is about.
fn at<T>(place: &str, result: Result<T>) -> Result<T> {
    result.map_err(|error| {
        if error.is_refusal() {
            CliError::bad_input(place, for_a_tool(&error))
        } else {
            error
        }
    })
}

// -- reading -----------------------------------------------------------------------

fn find(store: &Store, given: &Value) -> Result<Value> {
    let repo = text(given, "repo");
    match (given["pr"].as_i64(), repo) {
        (Some(pr), Some(repo)) => Ok(review::find(store, &repo, pr)?.into_document()),
        (Some(_), None) => Err(CliError::bad_input("pr", "it needs `repo` beside it")),
        (None, repo) => {
            let place = if repo.is_some() {
                " in this repository"
            } else {
                ""
            };
            let waiting = store.work_list(&WorkFilter {
                review_id: None,
                repo,
            })?;
            let mut found = json!({ "work": at_work(store, &waiting)? });
            if waiting.is_empty() {
                found["note"] = json!(format!(
                    "No review{place} is waiting for an agent. {LEFT_OUT}"
                ));
            }
            Ok(found)
        }
    }
}

/// The items, each with the Mac its session is on where Macs are joined.
fn at_work(store: &Store, items: &[WorkItem]) -> Result<Vec<Value>> {
    let caller = Caller::of_this_command(None)?;
    items
        .iter()
        .map(|item| {
            let mut document = work::document(item);
            work::say_where_the_session_is(store, item.review.id, &caller, &mut document)?;
            Ok(document)
        })
        .collect()
}

fn read(store: &Store, given: &Value) -> Result<Value> {
    let mut answer = json!({});
    if let Some(repo) = text(given, "rules_for") {
        answer["rules"] = rules::list(store, &repo)?.into_document();
    }
    let only = given["finding"].as_i64();
    let mut parts: Vec<&str> = given["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if only.is_some() && !parts.contains(&"findings") {
        parts.push("findings");
    }

    let Some(id) = given["review"].as_i64() else {
        if answer["rules"].is_null() || !parts.is_empty() {
            return Err(CliError::bad_input("review", "say which review to read"));
        }
        return Ok(answer);
    };
    let review = store.get_review(id)?;
    if parts.is_empty() {
        answer["summary"] = summary(store, &review)?;
    }
    for part in tools::PARTS.iter().filter(|part| parts.contains(part)) {
        answer[*part] = match *part {
            // The only thing a blind look may see, so nothing goes beside it, not a title.
            "problem" => json!(store.find_problem_statement(id)?),
            "brief" => json!(store.find_brief(id)?),
            "findings" => in_full(store, id, only)?,
            "draft" => json!({
                "draft": store.find_draft(id)?,
                "blocks": store.draft_sections(id)?,
                "user_edit": edit_in_full(store, id)?,
            }),
            // Refused until the user has approved the draft.
            "handover" => {
                let handover = store.draft_handover(id)?;
                json!({
                    "head": handover.review.head_sha,
                    "event": handover.draft.event,
                    "body": handover.draft.body,
                    "threads": handover.threads,
                })
            }
            "evidence" => match store.list_evidence_runs(id)?.last() {
                Some(run) => {
                    let document = store.evidence_document(id, run.run_n)?;
                    json!({ "run": run, "document": serde_json::from_str::<Value>(&document)? })
                }
                None => Value::Null,
            },
            "sources" => json!(store.review_provenance(id)?),
            "messages" => {
                // As `message list --unread` does, so the page shows that somebody looked.
                store.record_message_check(id)?;
                store.messages(id)?.iter().map(message::document).collect()
            }
            _ => json!(store.rounds(&review.repo, review.pr)?),
        };
    }
    Ok(answer)
}

/// What the user changed in the draft, with their text, for a session that writes it again.
fn edit_in_full(store: &Store, id: i64) -> Result<Value> {
    let Some(edit) = store.draft_edit(id)? else {
        return Ok(Value::Null);
    };
    let mut full = serde_json::to_value(&edit)?;
    full["text"] = json!(store.draft_version(id, edit.version)?.body);
    Ok(full)
}

fn in_full(store: &Store, id: i64, only: Option<i64>) -> Result<Value> {
    let found = match only {
        Some(seq) => vec![store.get_finding(id, seq)?],
        None => store.list_findings(id)?,
    };
    let outcomes = store.list_outcomes(id)?;
    found
        .iter()
        .map(|finding| {
            let mut full = serde_json::to_value(finding)?;
            full["user_decided"] = json!(store.developer_decided(id, finding.seq)?);
            full["outcomes"] = outcomes
                .iter()
                .filter(|outcome| outcome.finding_seq == finding.seq)
                .map(|outcome| json!(outcome))
                .collect();
            Ok(full)
        })
        .collect()
}

/// A finding in a line.
fn short(store: &Store, finding: &Finding) -> Result<Value> {
    Ok(json!({
        "finding": finding.seq,
        "severity": finding.severity,
        "title": finding::title_of(finding),
        "disposition": finding.disposition,
        "became": finding.round_status,
        "user_decided": store.developer_decided(finding.review_id, finding.seq)?,
    }))
}

fn shortened(store: &Store, findings: &[Finding]) -> Result<Vec<Value>> {
    findings
        .iter()
        .map(|finding| short(store, finding))
        .collect()
}

fn summary(store: &Store, review: &Review) -> Result<Value> {
    let id = review.id;
    let brief = match store.find_brief(id)? {
        None => "not written",
        Some(brief) if brief.is_confirmed() => "confirmed by the user",
        Some(brief) if brief.is_settled() => "needs no confirmation",
        Some(_) => "waits for the user to confirm it",
    };
    let edited = store.draft_edit(id)?.map(|edit| edit.version);
    let draft = store.find_draft(id)?.map(|draft| {
        json!({
            "user_edited_version": edited,
            "status": draft.status,
            "event": draft.event,
            "sent_back_note": draft.sent_back_note,
        })
    });
    let waiting = store.work_list(&WorkFilter {
        review_id: Some(id),
        repo: None,
    })?;
    let unread: Vec<Value> = store
        .unread_messages(Some(id))?
        .iter()
        .map(|message| {
            let mut short = json!({
                "message": message.seq,
                "step": message.step,
                "kind": message.kind,
                "body": clipped(&message.body),
            });
            message::mark_no_approval(message, &mut short);
            short
        })
        .collect();
    let mut summary = json!({
        "review": review,
        "brief": brief,
        "draft": draft,
        "steps": store.list_review_layers(id)?,
        "findings": shortened(store, &store.list_findings(id)?)?,
        "unread_messages": unread,
        "work": at_work(store, &waiting)?,
    });
    work::say_where_the_session_is(store, id, &Caller::of_this_command(None)?, &mut summary)?;
    Ok(summary)
}

// -- writing -----------------------------------------------------------------------

fn open(store: &Store, given: &Value) -> Result<Value> {
    let facts = ReviewFacts {
        title: text(given, "title"),
        ticket_id: text(given, "ticket"),
        ticket_url: text(given, "ticket_url"),
        changed_lines: given["changed_lines"].as_i64(),
        not_checked: text(given, "not_checked"),
    };
    let links = ReviewLinks {
        ledger_id: text(given, "ledger"),
        ..review::links_to(text(given, "session"))?
    };
    let repo = text(given, "repo").unwrap_or_default();
    let head = text(given, "head").unwrap_or_default();
    let pr = number(given, "pr")?;
    // `Unsaid`, always: that new commits need no new look is not a session's to say here.
    let mut answer = store
        .all_or_nothing(|| {
            review::open(store, &repo, pr, &head, &facts, DiffAtHead::Unsaid, links)
        })?
        .into_document();

    // The findings to carry come in a line each. `review_read` has them in full.
    let id = answer["review"]["id"].as_i64().unwrap_or_default();
    if let Some(earlier) = store.carryable(id)? {
        answer["carryable"] = json!({
            "from_review": earlier.from_review_id,
            "from_round": earlier.from_round,
            "findings": shortened(store, &earlier.findings)?,
        });
    }
    Ok(answer)
}

fn brief(store: &Store, given: &Value) -> Result<Value> {
    let id = number(given, "review")?;
    let part = |name: &str| given.get(name).cloned();
    let new: Option<NewBrief> = part("brief").map(|v| read_as(v, "brief")).transpose()?;
    let sources = part("sources").map(|v| read_as(v, "sources")).transpose()?;
    let criteria = part("criteria")
        .map(|v| read_as(v, "criteria"))
        .transpose()?;
    let changes = part("changes").map(|v| read_as(v, "changes")).transpose()?;
    let lint = part("lint").map(|v| read_as(v, "lint")).transpose()?;

    let mut wrote = Vec::new();
    store.all_or_nothing(|| {
        if let Some(new) = new {
            store.put_brief_from_session(id, new)?;
            wrote.push("brief");
        }
        if let Some(sources) = sources {
            store.put_review_sources(id, sources)?;
            wrote.push("sources");
        }
        if let Some(criteria) = criteria {
            store.put_acceptance_criteria(id, criteria)?;
            wrote.push("criteria");
        }
        if let Some(changes) = changes {
            store.put_file_changes(id, changes)?;
            wrote.push("changes");
        }
        if let Some(lint) = lint {
            store.put_description_lint(id, lint)?;
            wrote.push("lint");
        }
        if wrote.is_empty() {
            return Err(CliError::bad_input(
                "review_brief",
                "give at least one of brief, sources, criteria, changes and lint",
            ));
        }
        Ok(())
    })?;
    let held = store.find_brief(id)?;
    Ok(json!({
        "review": id,
        "wrote": wrote,
        "brief_confirmed": held.as_ref().is_some_and(|brief| brief.is_confirmed()),
        "waits_for_the_user": held.is_some_and(|brief| !brief.is_settled()),
    }))
}

fn progress(store: &Store, given: &Value) -> Result<Value> {
    let id = number(given, "review")?;
    let steps = store.all_or_nothing(|| {
        items(given, "steps")
            .iter()
            .enumerate()
            .map(|(n, step)| at(&format!("steps[{n}]"), one_step(store, id, step)))
            .collect::<Result<Vec<_>>>()
    })?;
    Ok(json!({ "review": id, "steps": steps }))
}

fn one_step(store: &Store, id: i64, given: &Value) -> Result<Value> {
    let step = number(given, "step")?;
    let state: ReviewLayerState = read_as(given["state"].clone(), "state")?;
    let facts: Option<Vec<NewLayerFact>> = given
        .get("facts")
        .map(|facts| read_as(facts.clone(), "facts"))
        .transpose()?;

    // Two steps end with the user's own act, and saying that they are over would say that
    // the user has acted. Without a brief or a draft there is nothing they can have done: such
    // a step can be skipped, not done.
    if matches!(state, ReviewLayerState::Done | ReviewLayerState::Skipped) {
        let done = state == ReviewLayerState::Done;
        let waits = if step == ReviewLayerName::Understand.number() {
            match store.find_brief(id)? {
                None => done.then_some("there is no brief that the user could have confirmed"),
                Some(brief) => {
                    (!brief.is_settled()).then_some("the user has not confirmed the brief")
                }
            }
        } else if step == ReviewLayerName::Draft.number() {
            match store.find_draft(id)? {
                None => done.then_some("there is no draft that the user could have approved"),
                Some(draft) => draft
                    .status
                    .is_writable()
                    .then_some("the user has not approved the draft"),
            }
        } else {
            None
        };
        if let Some(waits) = waits {
            return Err(CliError::bad_input(format!("step {step}"), waits));
        }
    }
    let detail = text(given, "detail");
    Ok(json!(layer::set(
        store,
        id,
        step,
        state,
        detail.as_deref(),
        facts
    )?))
}

fn findings(store: &Store, given: &Value) -> Result<Value> {
    let id = number(given, "review")?;
    // Before the write, because a rule may have to be looked up in the rulebook.
    let new = items(given, "add")
        .into_iter()
        .enumerate()
        .map(|(n, one)| {
            let place = format!("add[{n}]");
            let one: NewFinding = read_as(one, &place)?;
            at(&place, finding::with_its_rule(store, id, one))
        })
        .collect::<Result<Vec<_>>>()?;
    let changes = items(given, "change");
    if new.is_empty() && changes.is_empty() {
        return Err(CliError::bad_input(
            "review_findings",
            "give something to `add` or to `change`",
        ));
    }

    let (added, changed) = store.all_or_nothing(|| {
        let mut added = Vec::new();
        for (n, one) in new.into_iter().enumerate() {
            let once = store.add_finding_once(id, one).map_err(CliError::from);
            let (finding, is_new) = at(&format!("add[{n}]"), once)?;
            let mut line = short(store, &finding)?;
            if !is_new {
                line["was_there_already"] = json!(true);
            }
            added.push(line);
        }
        let mut changed = Vec::new();
        for (n, one) in changes.iter().enumerate() {
            let finding = at(&format!("change[{n}]"), one_change(store, id, one))?;
            changed.push(short(store, &finding)?);
        }
        Ok::<_, CliError>((added, changed))
    })?;
    Ok(json!({ "review": id, "added": added, "changed": changed }))
}

fn one_change(store: &Store, id: i64, given: &Value) -> Result<Finding> {
    let seq = number(given, "finding")?;
    let became: Option<RoundStatus> = given
        .get("became")
        .map(|became| read_as(became.clone(), "became"))
        .transpose()?;
    let disposition: Option<Disposition> = given
        .get("disposition")
        .map(|disposition| read_as(disposition.clone(), "disposition"))
        .transpose()?;
    let evidence: Option<Vec<String>> = given
        .get("evidence_ids")
        .map(|ids| read_as(ids.clone(), "evidence_ids"))
        .transpose()?;
    // A word that would be dropped is a word the session thinks was recorded.
    if became.is_none() && (given.get("checked").is_some() || given.get("commit").is_some()) {
        return Err(CliError::bad_input(
            "checked and commit",
            "they say how you know what `became` of it, which is missing",
        ));
    }
    if disposition.is_none() && given.get("reason").is_some() {
        return Err(CliError::bad_input(
            "reason",
            "it says why for `disposition`, which is missing",
        ));
    }
    if became.is_none() && disposition.is_none() && evidence.is_none() {
        return Err(CliError::bad_input(
            format!("F{seq}"),
            "say what `became` of it, or give a `disposition` or `evidence_ids`",
        ));
    }

    let here = store.find_finding(id, seq)?.is_some();
    match became {
        Some(status) => {
            let carry = FindingCarry {
                status,
                by: DecidedBy::Agent,
                checked: text(given, "checked"),
                commit: text(given, "commit"),
            };
            if here {
                store.finding_became_from_session(id, seq, &carry)?;
            } else {
                let from = round_with(store, id, seq)?;
                store.carry_finding_from_session(from, id, seq, &carry)?;
            }
        }
        None if !here => {
            round_with(store, id, seq)?;
            return Err(CliError::bad_input(
                format!("F{seq}"),
                "it is from an earlier round. Say what `became` of it, which brings it into \
                 this one",
            ));
        }
        None => {}
    }
    if let Some(disposition) = disposition {
        store.move_finding_from_session(id, seq, disposition, text(given, "reason"))?;
    }
    if let Some(ids) = evidence {
        store.cite_evidence_from_session(id, seq, &ids)?;
    }
    Ok(store.get_finding(id, seq)?)
}

/// The newest earlier round that holds this finding.
fn round_with(store: &Store, id: i64, seq: i64) -> Result<i64> {
    let mut earlier = store.previous_round(id)?;
    while let Some(round) = earlier {
        if store.find_finding(round.id, seq)?.is_some() {
            return Ok(round.id);
        }
        earlier = store.previous_round(round.id)?;
    }
    Err(CliError::bad_input(
        format!("F{seq}"),
        "this pull request has no finding with this number",
    ))
}

fn draft(store: &Store, given: &Value) -> Result<Value> {
    let id = number(given, "review")?;
    let blocks = items(given, "blocks")
        .iter()
        .enumerate()
        .map(|(n, block)| {
            Ok(NewDraftSection {
                kind: read_as(block["kind"].clone(), &format!("blocks[{n}].kind"))?,
                finding_seq: block["finding"].as_i64(),
                title: text(block, "title"),
                text: text(block, "text").unwrap_or_default(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if blocks.is_empty() {
        return Err(CliError::bad_input("blocks", "a draft needs at least one"));
    }
    let lint: Option<DraftLint> = given
        .get("lint")
        .map(|lint| read_as(lint.clone(), "lint"))
        .transpose()?;
    let written = store.put_draft_written_for(
        id,
        NewDraft {
            body: String::new(),
            status: if given["unfinished"] == true {
                DraftStatus::Drafting
            } else {
                DraftStatus::Ready
            },
            lint,
            sections: Some(blocks),
        },
        given["after_edit"].as_i64(),
        text(given, "commit").as_deref(),
    )?;
    let mut answer = json!({
        "review": id,
        "status": written.draft.status,
        "body": written.draft.body,
    });
    if !written.came_back.is_empty() {
        answer["user_had_removed"] = json!(written.came_back);
    }
    if !written.not_in.is_empty() {
        answer["user_changes_not_in"] = json!(written.not_in);
    }
    Ok(answer)
}

fn reply(store: &Store, given: &Value) -> Result<Value> {
    let id = number(given, "review")?;
    let asked = given["message"].as_i64();
    let body = text(given, "body");
    let answer = given.get("answer").map(Value::to_string);
    if body.is_some() && answer.is_some() {
        return Err(CliError::bad_input(
            "body and answer",
            "give the answer one way, not both",
        ));
    }
    if asked.is_none() && body.is_none() && answer.is_none() {
        return Err(CliError::bad_input(
            "message",
            "say which message was read, or give an answer",
        ));
    }

    store.all_or_nothing(|| {
        let mut done = json!({ "review": id });
        let mut step: Option<ReviewLayerName> = given
            .get("step")
            .map(|step| read_as(step.clone(), "step"))
            .transpose()?;
        if let Some(asked) = asked {
            let read = store.mark_message_read(id, asked, given["session"].as_str())?;
            step = step.or(Some(read.step));
            done["read"] = json!(read.seq);
        }
        let reply = match (&body, &answer) {
            (Some(body), _) => SessionReply::Prose(body),
            (None, Some(answer)) => SessionReply::Contract(answer),
            (None, None) => return Ok(done),
        };
        let step = step.ok_or_else(|| {
            CliError::bad_input("step", "it is needed when no `message` is answered")
        })?;
        let (written, is_new) = store.reply_once(id, step, reply, asked)?;
        done["answered_as"] = json!(written.seq);
        if !is_new {
            done["was_there_already"] = json!(true);
        }
        Ok(done)
    })
}

// -- posting -----------------------------------------------------------------------

const LOOK_AGAIN: &str = "Wait two minutes and call again: it first looks whether the review is \
there. Do not post it in another way.";

const NOT_AGAIN: &str = "This round cannot be posted again. They can edit the review on GitHub, \
or wait for another commit, which starts a new round.";

const NOT_IN_SAFE_MODE: &str = "Safe mode: nothing is posted to GitHub.";

/// Post the draft that the user approved, or a self-review. Everything that protects it is in [`post::post`],
/// which the command goes through as well. Nothing here says that anybody gave a go-ahead.
fn posted(given: &Value) -> std::result::Result<String, String> {
    // Before the store is opened.
    if review_desk_store::safe_mode() {
        return Err(NOT_IN_SAFE_MODE.to_string());
    }
    let nothing_yet = |error: CliError| format!("{}. Nothing was posted.", for_a_tool(&error));
    let id = number(given, "review").map_err(nothing_yet)?;
    let store = Store::open_default().map_err(|error| nothing_yet(error.into()))?;
    let brought = post::Brought {
        session: text(given, "session").unwrap_or_default(),
        line: None,
        at: None,
    };
    let done = post::post(&store, id, brought).map_err(|error| not_posted(&store, id, &error))?;

    // It is on GitHub now, so a read that fails must not look like a post that failed.
    let mut answer = json!({
        "review": id,
        "posted": true,
        "github_review": done.posted.github_review_id,
    });
    if done.sent.is_none() {
        answer["was_there_already"] = json!(true);
    }
    if done.posted.basis == PostBasis::SelfReview {
        let signed = store.get_draft(id).is_ok_and(|draft| !draft.self_review);
        answer["self_review"] = json!(match signed {
            true => "the user's own pull request. They approved it while it was being sent",
            false => "the user's own pull request, posted without their approval",
        });
    }
    if let (Ok(review), Ok(draft), Ok(threads)) = (
        store.get_review(id),
        store.get_draft(id),
        store.draft_threads(id),
    ) {
        answer["pull_request"] = json!(format!("{}#{}", review.repo, review.pr));
        answer["event"] = json!(draft.event);
        answer["comments"] = json!(threads.len());
        answer["link"] = json!(post::review_link(
            &review,
            &done.posted.github_review_id.unwrap_or_default()
        ));
    }
    Ok(answer.to_string())
}

/// Why review `id` was not posted, and what the session can do about it.
fn not_posted(store: &Store, id: i64, error: &CliError) -> String {
    // A self-review has no approval that could stand.
    let again = match store.find_draft(id) {
        Ok(Some(draft)) if draft.status == DraftStatus::Ready => "You can call again",
        _ => "The approval stands, so you can call again",
    };
    match error {
        CliError::Store(StoreError::SelfReviewStopped { why, .. }) => format!(
            "Review {id} is of the user's own pull request and needs no approval, but {why}. \
             Nothing was posted."
        ),
        CliError::WhoseUnknown { why } => format!(
            "GitHub did not say whether this is the user's own pull request: {}. So review {id} \
             needs their approval. Nothing was posted. Call again when GitHub answers, or tell \
             them that the draft waits.",
            why.trim_end().trim_end_matches('.')
        ),
        CliError::NotSignedOff => format!(
            "The user has not approved the draft of review {id}, and the Mac you are on may not \
             sign off. From there nothing is posted without their approval, not even a review of \
             their own pull request. Nothing was posted. Only they can approve it, on the page: \
             tell them that it waits."
        ),
        CliError::NotOwnAnyMore => format!(
            "GitHub no longer says that the account that posts opened this pull request. So \
             review {id} is one of somebody else's and needs the user's approval. Nothing was \
             posted. Tell them."
        ),
        CliError::ChangedMeanwhile { link, by_a_commit } => {
            let changed = if *by_a_commit {
                "The pull request got a new commit"
            } else {
                "Its draft was changed or sent back"
            };
            format!(
                "Review {id} is on GitHub: {link}. {changed} while it was being sent, too late \
                 to stop it. Tell the user. {NOT_AGAIN}"
            )
        }
        CliError::Store(StoreError::DraftStatus { found, .. }) => match found {
            DraftStatus::Posted => {
                format!("Review {id} is already posted. Nothing was posted again.")
            }
            DraftStatus::SentBack => format!(
                "The user sent the draft of review {id} back. Nothing was posted. Their note is \
                 in the `draft` part of review_read."
            ),
            DraftStatus::Approved => format!(
                "The approval of review {id} does not say what was approved, because it is from \
                 an older Review Desk. Nothing was posted. The user has to send the draft back \
                 and approve it again."
            ),
            // GitHub was not asked whose it is, or the sign-off has only just come off. So this
            // says nothing about whose it is.
            DraftStatus::Drafting => {
                let taken_off = store
                    .find_draft(id)
                    .is_ok_and(|draft| draft.is_some_and(|d| d.signoff_withdrawn_at.is_some()));
                let why = match taken_off {
                    true => format!(
                        "The approval of review {id} was taken off, because the pull request has \
                         a new commit. Nothing was posted. Look at the commit and write the \
                         draft again."
                    ),
                    false => format!(
                        "The draft of review {id} is not finished. Nothing was posted. Finish it."
                    ),
                };
                // From a Mac that may not sign off, whose it is makes no difference.
                let always = Caller::of_this_command(None).is_ok_and(|c| !c.may_sign_off());
                match always {
                    true => format!("{why} The user has to approve it after that."),
                    false => format!(
                        "{why} If it is somebody else's pull request, the user has to approve \
                         it after that."
                    ),
                }
            }
            DraftStatus::Ready => {
                let taken_off = store
                    .find_draft(id)
                    .is_ok_and(|draft| draft.is_some_and(|d| d.signoff_withdrawn_at.is_some()));
                if taken_off {
                    format!(
                        "The approval of review {id} was taken off, because the pull request has \
                         a new commit. Nothing was posted. The user has to approve the draft \
                         again."
                    )
                } else {
                    format!(
                        "The user has not approved the draft of review {id}, and it is not of \
                         their own pull request. Nothing was posted. Only they can approve it, \
                         on the page: tell them that it waits."
                    )
                }
            }
        },
        CliError::Store(StoreError::NotFound {
            entity: "draft", ..
        }) => format!("Review {id} has no draft. Nothing was posted."),
        CliError::Store(StoreError::ShownMoved { .. }) => format!(
            "The draft of review {id} is not the one that the user approved. Nothing was posted. \
             They have to send it back and approve it again."
        ),
        CliError::Store(StoreError::PostInFlight { .. }) => format!(
            "An earlier call to post review {id} has no answer yet, and the review may be on \
             GitHub. Nothing was posted now. Wait two minutes and call again. Do not post it in \
             another way."
        ),
        CliError::Store(StoreError::OlderOnGithub {
            github_review_id, ..
        }) => {
            let at = store.get_review(id).map_or_else(
                |_| github_review_id.clone(),
                |review| post::review_link(&review, github_review_id),
            );
            // A self-review never had an approval that could end.
            let unsigned = store.posted_tags(id).is_ok_and(|tags| {
                tags.iter().any(|tag| {
                    tag.basis == PostBasis::SelfReview
                        && tag.github_review_id.as_ref() == Some(github_review_id)
                })
            });
            let since = match unsigned {
                true => "its draft or the commit changed",
                false => "its approval ended",
            };
            format!(
                "Review {id} is already on GitHub: {at}. It was sent before {since}. \
                 Nothing was posted now. Tell the user. {NOT_AGAIN}"
            )
        }
        CliError::ApprovalEnded { link, by_a_commit } => {
            let ended = if *by_a_commit {
                "A new commit took the approval off"
            } else {
                "The user took the approval back"
            };
            format!(
                "Review {id} is on GitHub: {link}. {ended} while it was being sent, too late to \
                 stop it. Tell them. {NOT_AGAIN}"
            )
        }
        CliError::NotRecorded { link, .. } => format!(
            "Review {id} is on GitHub: {link}. Review Desk could not record that. Call again \
             after two minutes, so that it is recorded. It is not sent twice."
        ),
        // It says itself that nothing was posted, and what to do.
        CliError::Store(StoreError::ThreadOffHead { .. }) => format!("{}.", for_a_tool(error)),
        error if error.is_refusal() => format!("{}. Nothing was posted.", for_a_tool(error)),
        // Nothing has to be repaired first.
        CliError::TooLate | CliError::HeadUnknown | CliError::ApprovedAnew => {
            format!("Review {id} was not posted: {error}. {again}.")
        }
        // The record knows whether GitHub may have it: an attempt that certainly failed is
        // not in flight any more.
        error => {
            let why = for_a_tool(error);
            let why = why.trim_end().trim_end_matches('.');
            match store.pending_post(id) {
                Ok(None) => {
                    format!("Review {id} was not posted: {why}. {again} when that is repaired.")
                }
                _ => format!("It is not known whether review {id} was posted: {why}. {LOOK_AGAIN}"),
            }
        }
    }
}
