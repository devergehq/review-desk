//! The ten tools as a session sees them.
//!
//! Millryte passes on only the tools, arguments and values that are on its own list, and
//! compares that list with this one before a release. It reads `type`, `description`,
//! `properties`, `required`, `items`, `enum` and `additionalProperties`, and nothing else.
//! Every argument has one type. One tool's arguments stay under 5,000 bytes.

use review_desk_store::{
    AnswerKind, Basis, CriterionStatus, DescriptionLintStatus, Disposition, DraftSectionKind,
    FileCheck, HunkLineMarker, OptionProposer, ProblemVerdict, ReplyCall, ReviewLayerName,
    ReviewLayerState, Severity, SourceKind, SuggestionType, Verification,
};
use serde_json::{json, Map, Value};

/// What `review_read` gives in full.
pub(super) const PARTS: [&str; 9] = [
    "problem", "brief", "findings", "draft", "handover", "evidence", "sources", "messages",
    "rounds",
];

/// What a session may say became of a finding. `accepted` is not here: only the user accepts
/// an author's reason.
const BECAME: [&str; 5] = ["new", "fixed", "still_open", "withdrawn", "ticketed"];

fn text() -> Value {
    json!({ "type": "string" })
}

fn said(about: &str) -> Value {
    json!({ "type": "string", "description": about })
}

fn number() -> Value {
    json!({ "type": "integer" })
}

fn counted(about: &str) -> Value {
    json!({ "type": "integer", "description": about })
}

fn yes_or_no() -> Value {
    json!({ "type": "boolean" })
}

fn list(items: Value) -> Value {
    json!({ "type": "array", "items": items })
}

fn one_of<T: ToString>(values: impl IntoIterator<Item = T>) -> Value {
    let values: Vec<String> = values.into_iter().map(|value| value.to_string()).collect();
    json!({ "type": "string", "enum": values })
}

/// An object with these fields. A `*` behind a name says that it is needed.
fn object<const N: usize>(fields: [(&str, Value); N]) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for (name, takes) in fields {
        let bare = name.trim_end_matches('*');
        if bare != name {
            required.push(bare.to_string());
        }
        properties.insert(bare.to_string(), takes);
    }
    json!({
        "type": "object", "properties": properties, "required": required,
        "additionalProperties": false,
    })
}

fn about(mut takes: Value, words: &str) -> Value {
    takes["description"] = json!(words);
    takes
}

pub(super) fn all() -> Vec<Value> {
    let review = || counted("The review's number");
    let from = || counted("Where a long answer goes on");
    [
        (
            "review_find",
            "Reviews that wait for an agent, or all rounds of one pull request.",
            object([
                ("repo", said("owner/repo")),
                ("pr", counted("Pull request. Needs `repo`")),
                ("from", from()),
            ]),
        ),
        (
            "review_search",
            "Search the findings of all reviews, to see whether a mistake has been made before. \
             Newest first, a finding of several rounds once. Two are a repeated mistake only on \
             two pull requests, and if they are the same is for you to judge: read one in full \
             with review_read and `finding`. Changes nothing and marks nothing as read.",
            object([
                (
                    "words",
                    said(
                        "All of them have to be in the title or the claim. Part of a word \
                         counts. Needed without `rule`",
                    ),
                ),
                ("repo", said("owner/repo. Left out, all of them")),
                ("rule", said("Only findings that name this rule: `R7`")),
                ("from", from()),
            ]),
        ),
        (
            "review_open",
            "Open the review of a pull request at a commit, or get the one that is there. A new \
             commit moves a round that is not posted yet, which takes the user's approval off it.",
            object([
                ("repo*", said("owner/repo")),
                ("pr*", number()),
                ("head*", said("The commit under review")),
                ("title", text()),
                ("ticket", text()),
                ("ticket_url", text()),
                ("changed_lines", counted("Added plus deleted")),
                ("not_checked", said("What the review leaves out")),
                ("session", said("Your Allele session id")),
                ("ledger", said("The dispatcher's entry")),
            ]),
        ),
        (
            "review_read",
            "Read a review. Without `parts`: its state, steps, findings in a line each, and \
             unread messages. Marks nothing as read.",
            object([
                ("review", review()),
                (
                    "parts",
                    about(
                        list(one_of(PARTS)),
                        "What to read in full. `problem` alone gives nothing of the change, for \
                         a blind look",
                    ),
                ),
                ("finding", counted("Only this finding, in full")),
                ("rules_for", said("owner/repo: the rules in force there")),
                ("from", from()),
            ]),
        ),
        ("review_brief", BRIEF, brief()),
        (
            "review_progress",
            "Record how far a review's steps are.",
            object([
                ("review*", review()),
                (
                    "steps*",
                    list(object([
                        (
                            "step*",
                            counted(
                                "1 lint, 2 understand, 3 alternatives, 4 solution map, 5 code \
                                 review, 6 draft, 7 harvest",
                            ),
                        ),
                        ("state*", one_of(ReviewLayerState::ALL)),
                        ("detail", said("A few words, such as `6 findings`")),
                        (
                            "facts",
                            about(
                                list(object([("label*", text()), ("value*", text())])),
                                "Replaces the step's facts. Left out, they stay",
                            ),
                        ),
                    ])),
                ),
            ]),
        ),
        (
            "review_findings",
            "Add findings, or say what became of earlier ones: all of them or none. A finding \
             the user has decided on is not changed.",
            object([
                ("review*", review()),
                ("add", list(finding())),
                ("change", list(change())),
            ]),
        ),
        (
            "review_draft",
            "Write the review as it would be posted, for the user to approve, or for review_post \
             if it is their own pull request. Replaces the draft. \
             Refused once it is approved. A finding the user kept has to stay in it, in their \
             words if they wrote some. If the user edited the draft, take their changes in first: \
             `user_edit` in the `draft` part of review_read.",
            object([
                ("review*", review()),
                (
                    "blocks*",
                    list(object([
                        ("kind*", one_of(DraftSectionKind::ALL)),
                        ("text*", said("Markdown")),
                        ("finding", counted("The finding a block is about")),
                        ("title", said("Left out, the finding's own")),
                    ])),
                ),
                (
                    "lint",
                    about(
                        object([
                            ("passes", yes_or_no()),
                            ("visible_words", number()),
                            ("word_budget", number()),
                            ("findings_in_body", number()),
                            ("findings_expected", number()),
                            ("raised_before_on_pr", number()),
                            ("errors", text()),
                            ("checked_at", counted("Seconds since 1970")),
                        ]),
                        "What the review linter said",
                    ),
                ),
                (
                    "unfinished",
                    json!({ "type": "boolean", "description": "Save it, not ready to read" }),
                ),
                (
                    "commit",
                    said("The commit you read. Needed for the user's own pull request"),
                ),
                (
                    "after_edit",
                    counted("The `version` of the user's edit that this draft takes in"),
                ),
            ]),
        ),
        (
            "review_post",
            "Post the draft to GitHub, as the user's own review. On somebody else's pull request \
             only after the user approved it on the page, and that is the go-ahead: do not ask \
             again. On the user's own pull request without approval, always as a comment, if the \
             review linter passed on this text and commit and your Mac may sign off. GitHub says \
             whose it is, not you. If GitHub's answer is lost, wait two minutes and call again: \
             it first looks whether the review is there.",
            object([
                ("review*", review()),
                ("session*", said("Your Allele session id")),
            ]),
        ),
        (
            "review_message",
            "Mark the user's message on a review as read, or answer it. With neither `body` nor \
             `answer` it is only marked. It can still be read again.",
            object([
                ("review*", review()),
                ("message", counted("The user's message this is about")),
                ("session", said("Your Allele session id")),
                (
                    "step",
                    about(one_of(ReviewLayerName::ALL), "Left out, the message's own"),
                ),
                ("body", said("The answer in prose. `answer` is drawn better")),
                ("answer", answer()),
            ]),
        ),
    ]
    .into_iter()
    .map(|(name, description, takes)| {
        json!({ "name": name, "description": description, "inputSchema": takes })
    })
    .collect()
}

const BRIEF: &str = "Write what the change is for and how it was understood. Each part that is \
given replaces the one there. A brief that says something new takes the user's confirmation off, \
and they are asked again.";

fn brief() -> Value {
    let flow = || {
        list(list(object([
            ("title*", text()),
            ("note", text()),
            ("problem", number()),
        ])))
    };
    let files = list(object([
        ("path*", text()),
        ("lines_added", number()),
        ("lines_removed", number()),
        ("in_diff", yes_or_no()),
    ]));
    object([
        ("review*", counted("The review's number")),
        (
            "brief",
            object([
                ("problem*", text()),
                ("headline", text()),
                ("how_it_works_today", text()),
                ("flow_before", flow()),
                ("flow_after", flow()),
                ("flow_before_caption", text()),
                ("flow_after_caption", text()),
                (
                    "problems",
                    list(object([
                        ("number*", number()),
                        ("label", text()),
                        ("was_wrong*", text()),
                        ("now_fixed", text()),
                        ("detail_title", text()),
                        ("detail_before", list(text())),
                        ("detail_after", list(text())),
                    ])),
                ),
                (
                    "support_table",
                    object([
                        ("title", text()),
                        ("columns*", list(text())),
                        ("rows*", list(list(text()))),
                    ]),
                ),
                (
                    "options",
                    list(object([
                        ("key*", text()),
                        ("title*", text()),
                        ("argument_for*", text()),
                        ("argument_against*", text()),
                        ("chosen*", yes_or_no()),
                        ("proposed_by", one_of(OptionProposer::ALL)),
                        (
                            "verdicts",
                            list(object([
                                ("problem*", number()),
                                ("verdict*", one_of(ProblemVerdict::ALL)),
                                ("why", text()),
                            ])),
                        ),
                    ])),
                ),
                (
                    "blind_pass",
                    object([
                        ("given*", text()),
                        ("pick_key", text()),
                        ("pick_why", text()),
                        ("looked_up*", text()),
                        ("questions", list(text())),
                    ]),
                ),
                (
                    "parts",
                    list(object([
                        ("title*", text()),
                        ("summary*", text()),
                        ("one_line", text()),
                        ("fixes", list(number())),
                        ("files", files),
                    ])),
                ),
                (
                    "open_choices",
                    list(object([
                        ("left_open*", text()),
                        ("chosen*", text()),
                        ("why*", text()),
                        ("departs_from_ticket", yes_or_no()),
                        ("finding_seq", number()),
                    ])),
                ),
                (
                    "disagreements",
                    list(object([
                        ("description_says*", text()),
                        ("code_does*", text()),
                        ("finding_seq*", number()),
                    ])),
                ),
                ("approach_verdict", text()),
                ("provenance", text()),
            ]),
        ),
        (
            "sources",
            list(object([
                ("kind*", one_of(SourceKind::ALL)),
                ("label*", text()),
                ("link", text()),
                ("status", text()),
                ("note", text()),
            ])),
        ),
        (
            "criteria",
            list(object([
                ("text*", text()),
                ("status*", one_of(CriterionStatus::ALL)),
                ("finding_seq", counted("Needed for not_met")),
                ("file", text()),
                ("line", number()),
                ("note", text()),
            ])),
        ),
        (
            "changes",
            list(object([
                ("path*", text()),
                ("summary*", text()),
                ("lines_added", number()),
                ("lines_removed", number()),
                ("checked*", one_of(FileCheck::ALL)),
                ("how_checked", text()),
            ])),
        ),
        (
            "lint",
            list(object([
                ("label*", text()),
                ("status*", one_of(DescriptionLintStatus::ALL)),
                ("detail", text()),
            ])),
        ),
    ])
}

fn finding() -> Value {
    object([
        ("lens*", text()),
        ("severity*", one_of(Severity::ALL)),
        ("claim*", text()),
        ("title", said("One line")),
        (
            "rule",
            said("The rule it rests on, as `rules_for` shows it: `R7`"),
        ),
        ("file", text()),
        ("line", number()),
        ("line_sha", said("The commit the line was counted on")),
        ("evidence", text()),
        (
            "evidence_ids",
            about(list(text()), "Items of the evidence run: `E-12`"),
        ),
        ("why_it_matters", text()),
        (
            "inline_comment",
            said("The comment as it will be posted on the line"),
        ),
        ("proof", text()),
        ("proof_note", text()),
        ("verification", one_of(Verification::ALL)),
        ("suggested_fix", text()),
        ("fix_references", list(text())),
        (
            "hunk",
            object([
                ("file*", text()),
                ("start_line*", number()),
                (
                    "lines*",
                    list(object([
                        ("marker*", one_of(HunkLineMarker::ALL)),
                        ("text*", text()),
                    ])),
                ),
            ]),
        ),
        (
            "flagged_line",
            counted("The line in the hunk the comment is on"),
        ),
        ("disposition", one_of(Disposition::ALL)),
        ("disposition_reason", text()),
        ("introduced_by_commit", text()),
        (
            "introduced_by_seq",
            counted("The finding whose fix caused it"),
        ),
    ])
}

fn change() -> Value {
    object([
        ("finding*", number()),
        (
            "became",
            about(
                one_of(BECAME),
                "What became of it in this round. One from an earlier round is carried into it",
            ),
        ),
        ("checked", said("How you know")),
        ("commit", said("The commit it rests on")),
        ("disposition", one_of(Disposition::ALL)),
        ("reason", said("Why it is held back or suppressed")),
        (
            "evidence_ids",
            about(list(text()), "Replaces the ones it has"),
        ),
    ])
}

/// The answer contract, `docs/answer-contract.md`. Its limits are checked when it is parsed.
fn answer() -> Value {
    let finding = || said("F9");
    let takes = object([
        ("kind*", one_of(AnswerKind::ALL)),
        (
            "headline*",
            said("The answer in one sentence, at most 140 characters"),
        ),
        (
            "about",
            about(
                object([
                    ("step", text()),
                    ("finding", finding()),
                    ("reply", finding()),
                ]),
                "One of the three",
            ),
        ),
        (
            "points",
            list(object([("basis*", one_of(Basis::ALL)), ("text*", text())])),
        ),
        (
            "cites",
            about(
                list(text()),
                "Needed for a claim: F9, path/file.php:41, a commit",
            ),
        ),
        ("not_sure", said("What you could not check")),
        (
            "suggests",
            about(
                list(object([
                    ("type*", one_of(SuggestionType::ALL)),
                    ("finding", finding()),
                    ("severity", one_of(Severity::ALL)),
                    ("title", text()),
                    ("where", text()),
                    ("basis", one_of(Basis::ALL)),
                    ("from", one_of(Severity::ALL)),
                    ("to", one_of(Severity::ALL)),
                    ("why", text()),
                    ("text", text()),
                    ("call", one_of(ReplyCall::ALL)),
                    ("words", text()),
                    ("question", text()),
                ])),
                "At most 3. The user takes them or not",
            ),
        ),
        (
            "activity",
            about(
                list(text()),
                "Only while `kind` is `working`: what you are doing",
            ),
        ),
        (
            "asked",
            said("The question as you got it, only without `message`"),
        ),
    ]);
    about(takes, "Instead of `body`: an answer in parts")
}
