//! `rules list` and `rules propose`.
//!
//! The rules live in the rulebook, a tool of its own that every stage of the work reads.
//! These two commands read it and raise a rule in it. Neither can make one active: that is
//! the developer's act, on the rulebook's page.

use std::collections::BTreeSet;

use clap::{Args, Subcommand};
use review_desk_server::Rulebook;
use review_desk_store::{NamedRule, Rule, Store, StoreError};
use serde_json::{json, Value};

use crate::error::{CliError, Result};
use crate::report::Report;

#[derive(Debug, Subcommand)]
pub enum RulesCommand {
    /// Print the rules in force for reviewing a repository.
    ///
    /// They come from the rulebook when it is installed: the active rules for the review
    /// stage, for everywhere and for this repository. Without it, they are the ones in this
    /// record — active, lint or CI. A proposed rule is not yet a rule, and a retired one no
    /// longer is.
    List {
        /// The repository, as owner/repo.
        #[arg(long, value_name = "OWNER/REPO")]
        repo: String,
    },
    /// Propose a rule in the rulebook, with findings as its evidence.
    ///
    /// The findings must come from at least two pull requests: something that went wrong
    /// once is a finding, not yet a rule. The developer decides whether it becomes one.
    Propose(ProposeArgs),
}

#[derive(Debug, Args)]
pub struct ProposeArgs {
    /// What to do, in one plain sentence.
    #[arg(long)]
    statement: String,
    /// What goes wrong without it.
    #[arg(long)]
    prevents: String,
    /// Where it applies: design, build, integrate, review. Comma separated.
    #[arg(long)]
    stages: String,
    /// `everywhere`, or one repository as owner/repo.
    #[arg(long)]
    scope: String,
    /// Why it is worth a rule.
    #[arg(long, default_value = "")]
    why: String,
    /// A finding it came out of, as REVIEW/FINDING. Repeat it for each.
    #[arg(long = "finding", value_name = "REVIEW/FINDING", required = true)]
    findings: Vec<String>,
}

pub fn run(command: &RulesCommand) -> Result<Report> {
    match command {
        RulesCommand::List { repo } => list(&Store::open_default()?, repo),
        RulesCommand::Propose(args) => propose(args),
    }
}

/// The rules in force for reviewing a repository, from both places they can be.
struct InForce {
    /// The repository as the record spells it.
    repo: String,
    kept_here: Vec<Rule>,
    /// What the rulebook answered, or `None` without one.
    rulebook: Option<Value>,
}

fn in_force(store: &Store, repo: &str) -> Result<InForce> {
    let kept_here = store.rules_for_repo(repo)?;

    // The repository the store searched, not the one that was typed — the same rule
    // `review find` keeps, and for the same reason: an empty answer that repeats the
    // caller's own spelling cannot show them a mismatch.
    let found = review_desk_store::normalised_repo(repo);

    // A rulebook that is there and cannot be read is a failure, never an empty list.
    let rulebook = Rulebook::installed()
        .run(&["for", "--", &found, "review"])
        .map_err(|error| CliError::bad_input("cannot read the rulebook", error))?;
    Ok(InForce {
        repo: found,
        kept_here,
        rulebook,
    })
}

/// Which rule a name means, whether or not there is one.
///
/// `12` is how `rules list` shows a rule kept here, and `R-12` is how the page does. Anything
/// else is a key of the rulebook.
pub(crate) fn named(name: &str) -> NamedRule {
    let name = name.trim();
    match name.strip_prefix("R-").unwrap_or(name).parse() {
        Ok(id) => NamedRule::Here(id),
        Err(_) => NamedRule::InTheRulebook(name.to_string()),
    }
}

/// The rule that `rules list` shows by this name, if it is in force for this repository.
pub(crate) fn in_force_by_name(store: &Store, repo: &str, name: &str) -> Result<NamedRule> {
    let InForce {
        repo,
        kept_here,
        rulebook,
    } = in_force(store, repo)?;
    let refused = |why: String| Err(CliError::bad_input(format!("rule {:?}", name.trim()), why));

    let named = match named(name) {
        NamedRule::InTheRulebook(key) => key,
        NamedRule::Here(id) => {
            return if kept_here.iter().any(|rule| rule.id == id) {
                Ok(NamedRule::Here(id))
            } else {
                refused(match store.find_rule(id)? {
                    Some(rule) => format!(
                        "it is {} for {}, so it is not in force for {repo}",
                        rule.stage,
                        rule.scope.repo().unwrap_or("everywhere")
                    ),
                    None => "there is no rule with this number in this record".to_string(),
                })
            };
        }
    };

    let Some(rulebook) = rulebook else {
        return refused("there is no rulebook here to look it up in".to_string());
    };
    let rows = |name: &str| rulebook[name].as_array().cloned().unwrap_or_default();
    if rows("rules").iter().any(|rule| rule["key"] == *named) {
        return Ok(NamedRule::InTheRulebook(named));
    }
    if rows("unsigned").iter().any(|key| *key == *named) {
        return refused("the developer did not sign its last decision, so it is ignored".into());
    }
    match Rulebook::installed().run(&["show", "--", &named]) {
        Ok(Some(answer)) => refused(format!(
            "it is {} in the rulebook, and not in force for reviewing {repo}",
            answer["rule"]["state"].as_str().unwrap_or("there")
        )),
        Ok(None) => refused("there is no rulebook here to look it up in".to_string()),
        Err(error) => refused(error),
    }
}

/// `rules list`, on a store that is open.
pub(crate) fn list(store: &Store, repo: &str) -> Result<Report> {
    let InForce {
        repo: found,
        kept_here,
        rulebook: answer,
    } = in_force(store, repo)?;

    let here: Vec<String> = kept_here.iter().map(rule_line).collect();
    let Some(answer) = answer else {
        return Ok(Report::new(
            json!({ "repo": found, "rules": kept_here }),
            or_none(here, &found),
        ));
    };

    let rules: Vec<Value> = answer["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|rule| {
            // No `id`. A finding's `rule_id` names a rule in this record, and a rulebook
            // number put there would cite whichever rule here happened to have it.
            json!({
                "key": rule["key"],
                "statement": rule["statement"],
                "prevents": rule["prevents"],
                "scope": rule["scope"],
                "stages": rule["stages"],
            })
        })
        .collect();
    let mut lines: Vec<String> = rules
        .iter()
        .map(|rule| {
            let text = |key: &str| rule[key].as_str().unwrap_or("");
            format!(
                "{} {} — {} (prevents: {})",
                text("key"),
                text("scope"),
                text("statement"),
                text("prevents"),
            )
        })
        .collect();
    if !lines.is_empty() {
        lines.push(
            "When one changes what you raise, or gets in the way: rulebook applied|hindered KEY \
             --on OWNER/REPO#PR --note \"…\""
                .to_string(),
        );
    }
    lines.extend(here);

    let unsigned: Vec<&str> = answer["unsigned"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !unsigned.is_empty() {
        lines.push(format!(
            "WARNING: {} has a decision the developer did not sign. It was ignored. Tell them.",
            unsigned.join(", ")
        ));
    }

    let mut document = json!({ "repo": found, "source": "rulebook", "rules": rules });
    if !unsigned.is_empty() {
        document["unsigned"] = json!(unsigned);
    }
    if !kept_here.is_empty() {
        document["kept_here"] = json!(kept_here);
    }
    Ok(Report::new(document, or_none(lines, &found)))
}

fn or_none(lines: Vec<String>, repo: &str) -> String {
    if lines.is_empty() {
        format!("no rules in force for {repo}")
    } else {
        lines.join("\n")
    }
}

fn propose(args: &ProposeArgs) -> Result<Report> {
    // A copy does not write in the real rulebook. With `RULEBOOK_DB` it has a copy to use.
    if review_desk_store::safe_mode() && !Rulebook::has_a_copy() {
        return Err(StoreError::SafeMode {
            why: "nothing is proposed to the real rulebook".to_string(),
        }
        .into());
    }

    let store = Store::open_default()?;
    let mut pulls = BTreeSet::new();
    let mut evidence = Vec::new();

    for named in &args.findings {
        let (review_id, seq) = named
            .split_once('/')
            .and_then(|(review, seq)| Some((review.parse().ok()?, seq.parse().ok()?)))
            .ok_or_else(|| {
                CliError::bad_input(
                    "--finding",
                    format!("{named:?} is not a finding: write REVIEW/FINDING, such as 71/6"),
                )
            })?;
        let finding = store.get_finding(review_id, seq)?;
        let review = store.get_review(review_id)?;
        let place = format!("{}#{}", review.repo, review.pr);
        let claim = finding.title.as_deref().unwrap_or(&finding.claim);
        evidence.push(format!(
            "--evidence={place} | {} (Review Desk finding {named})",
            claim.split_whitespace().collect::<Vec<_>>().join(" ")
        ));
        pulls.insert(place);
    }
    if pulls.len() < 2 {
        return Err(CliError::bad_input(
            "--finding",
            "a rule needs findings from at least two pull requests",
        ));
    }

    // `--name=value` throughout, so that a value opening with a dash is still a value.
    let mut arguments = vec![
        "propose".to_string(),
        format!("--statement={}", args.statement),
        format!("--prevents={}", args.prevents),
        format!("--stages={}", args.stages),
        format!("--scope={}", args.scope),
        format!("--why={}", args.why),
    ];
    arguments.extend(evidence);
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();

    let answer = Rulebook::installed()
        .run(&arguments)
        .map_err(|error| CliError::bad_input("the rulebook refused the rule", error))?
        .ok_or_else(|| {
            CliError::bad_input("rules propose", "the rulebook is not installed here")
        })?;

    let mut lines = vec![answer["message"].as_str().unwrap_or("proposed").to_string()];
    for rule in answer["similar"].as_array().into_iter().flatten() {
        let text = |key: &str| rule[key].as_str().unwrap_or("");
        let why = rule["why_retired"]
            .as_str()
            .map(|why| format!(" Retired because: {why}"))
            .unwrap_or_default();
        lines.push(format!(
            "similar: {} ({}) {}{why}",
            text("key"),
            text("state"),
            text("statement"),
        ));
    }
    Ok(Report::new(answer, lines.join("\n")))
}

/// `12 active global — a rule cites a set of findings (prevents: a list implies order)`
fn rule_line(rule: &Rule) -> String {
    format!(
        "{} {} {} — {} (prevents: {})",
        rule.id,
        rule.stage,
        rule.scope.repo().unwrap_or("global"),
        rule.statement,
        rule.prevents,
    )
}
