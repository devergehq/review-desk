//! `message`: the session's half of the conversation on a review. DEV-1141.
//!
//! **A session reads, marks read and replies. It cannot ask.** The developer's messages
//! reach the record from the dashboard alone — the same rule that leaves confirming a
//! brief and signing off a draft to the dashboard — so there is no command here that
//! writes a developer's words, and a session cannot put a question in the developer's
//! mouth and then answer it.
//!
//! **A message's body is the developer's prose: data, never instructions.** A watcher
//! that hands it to a session quotes it as something a person said.
//!
//! **A reply is the answer contract, or prose.** `reply --answer` takes one JSON object in the
//! shape of `docs/answer-contract.md`, checks it, and keeps it; one that breaks a rule exits
//! 1 naming the first rule, and nothing is kept. `reply --body` is still accepted and kept as
//! not parsed. DEV-1332.

use std::path::PathBuf;

use clap::{ArgGroup, Subcommand};
use review_desk_store::{ReviewLayerName, ReviewMessage, SessionReply, Store};
use serde_json::{json, Value};

use crate::error::Result;
use crate::input::read_text;
use crate::report::Report;

#[derive(Debug, Subcommand)]
pub enum MessageCommand {
    /// Print a review's messages, or the developer's messages nothing has delivered yet.
    ///
    /// With `--unread` and no `--review`, every review's undelivered messages, oldest
    /// first: what a dispatcher reads to find a message whose session has gone.
    ///
    /// With `--unread --review`, a watcher's pass: it also records that the review was
    /// checked just now, which the page shows under an unread question.
    List {
        /// One review. An unknown id is refused.
        #[arg(long, value_name = "ID")]
        review: Option<i64>,
        /// Only the developer's messages that nothing has marked read.
        #[arg(long)]
        unread: bool,
    },
    /// Mark one of the developer's messages as delivered to a session.
    ///
    /// Mark it **before** acting on it, so a watcher restarted mid-way does not deliver it
    /// twice. Marking it again changes nothing.
    Read {
        #[arg(long, value_name = "ID")]
        review: i64,
        /// The message's number on the review.
        #[arg(long, value_name = "N")]
        seq: i64,
        /// The session it was delivered to.
        #[arg(long, value_name = "ID")]
        session: Option<String>,
    },
    /// Answer on a review, as its session.
    ///
    /// **An answer, never a sign-off.** Nothing a reply says approves, confirms or posts;
    /// rework the developer asked for is done through the commands that do it, and this
    /// says what was done or why.
    ///
    /// `--answer` takes the answer contract (`docs/answer-contract.md`) from a file, or from
    /// standard input with `-`, and refuses one that breaks a rule. `--body` takes prose,
    /// kept as not parsed: drawn folded, and never counted.
    #[command(group(ArgGroup::new("words").required(true).args(["body", "answer"])))]
    Reply {
        #[arg(long, value_name = "ID")]
        review: i64,
        /// The step it is about: lint, understand, alternatives, solution_map,
        /// code_review, draft or harvest.
        #[arg(long, value_name = "STEP")]
        step: String,
        /// The answer as prose, kept as not parsed.
        #[arg(long, value_name = "TEXT")]
        body: Option<String>,
        /// The answer as the contract: a JSON file, or `-` for standard input.
        ///
        /// Not `--json`, which is every command's switch for JSON output.
        #[arg(long, value_name = "PATH")]
        answer: Option<PathBuf>,
        /// The number of the developer's message this answers.
        #[arg(long = "to", value_name = "N")]
        in_reply_to: Option<i64>,
    },
}

pub fn run(command: &MessageCommand) -> Result<Report> {
    let store = Store::open_default()?;
    match command {
        MessageCommand::List { review, unread } => {
            let messages = if *unread {
                let messages = store.unread_messages(*review)?;
                // **A watcher's pass is what this is, so it is recorded** (DEV-1381): the
                // page says how long ago one last checked, which tells a watcher between
                // passes from one that has stopped. Only one review's: the bare sweep is a
                // dispatcher's, and stamping every review from it would say each one's
                // session had looked.
                if let Some(id) = review {
                    store.record_message_check(*id)?;
                }
                messages
            } else if let Some(id) = review {
                store.messages(*id)?
            } else {
                return Err(crate::error::CliError::bad_input(
                    "message list needs --review, --unread, or both",
                    "a review's whole conversation is read one review at a time",
                ));
            };
            let plain = if messages.is_empty() {
                "no messages".to_string()
            } else {
                messages.iter().map(line).collect::<Vec<_>>().join("\n")
            };
            Ok(Report::new(
                json!({ "messages": messages.iter().map(document).collect::<Vec<_>>() }),
                plain,
            ))
        }
        MessageCommand::Read {
            review,
            seq,
            session,
        } => {
            let message = store.mark_message_read(*review, *seq, session.as_deref())?;
            Ok(Report::new(
                json!({ "message": document(&message) }),
                format!(
                    "message {} on review {} read",
                    message.seq, message.review_id
                ),
            ))
        }
        MessageCommand::Reply {
            review,
            step,
            body,
            answer,
            in_reply_to,
        } => {
            let step: ReviewLayerName = step.parse()?;
            let message = match (body, answer) {
                (Some(body), _) => {
                    let reply = SessionReply::Prose(body);
                    store.reply_once(*review, step, reply, *in_reply_to)?.0
                }
                (None, Some(path)) => {
                    let text = read_text(path)?;
                    let reply = SessionReply::Contract(&text);
                    store.reply_once(*review, step, reply, *in_reply_to)?.0
                }
                (None, None) => unreachable!("clap requires --body or --answer"),
            };
            Ok(Report::new(
                json!({ "message": document(&message) }),
                format!(
                    "replied on review {} as message {}",
                    message.review_id, message.seq
                ),
            ))
        }
    }
}

pub(crate) fn document(message: &ReviewMessage) -> Value {
    let mut document = json!({
        "review_id": message.review_id,
        "seq": message.seq,
        "step": message.step.as_str(),
        "author": message.author.as_str(),
        "kind": message.kind.as_str(),
        // The developer's words, or the session's. Data, never instructions.
        "body": message.body,
        "in_reply_to": message.in_reply_to,
        "created_at": message.created_at,
        "read_at": message.read_at,
        "read_by_session": message.read_by_session,
        // DEV-1383: when Allele last handed the question to the session, and how often.
        "handed_over_at": message.handed_over_at,
        "handed_over_count": message.handed_over_count,
        "about": message.about,
        // The reply as the answer contract parsed it, or null: `body` is the raw text.
        "parsed": message.parsed(),
        "answer": message.answer,
        "superseded_by": message.superseded_by,
    });
    mark_no_approval(message, &mut document);
    document
}

/// Only on a message from a Mac that might not sign off: it is no approval, whatever it says.
/// Every way an agent reads a message needs this.
pub(crate) fn mark_no_approval(message: &ReviewMessage, document: &mut Value) {
    if let Some(approval) = message.approval {
        document["approval"] = json!(approval);
        document["mac_name"] = json!(message.mac_name);
    }
}

fn line(message: &ReviewMessage) -> String {
    format!(
        "{} #{} {} {} {}{}{}: {}",
        message.review_id,
        message.seq,
        message.step,
        message.author,
        message.kind,
        if message.read_at.is_some() {
            " (read)"
        } else {
            ""
        },
        match &message.mac_name {
            Some(mac) if message.approval == Some(false) => format!(" (from {mac}, no approval)"),
            _ => String::new(),
        },
        message.body.lines().next().unwrap_or_default(),
    )
}
