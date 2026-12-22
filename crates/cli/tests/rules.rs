//! `rules list`: what a review is told to look for before it reads a diff.
//!
//! DEV-851 leaves writing rules out of the command line, so these seed through the store
//! crate — the same crate the binary goes through, and the only code that opens the
//! database file.

mod common;

use common::Desk;
use review_desk_store::{NewRule, RuleScope, RuleStage, Store};

/// A rule in one scope at one stage.
fn rule(statement: &str, scope: RuleScope, stage: RuleStage) -> NewRule {
    NewRule {
        statement: statement.to_string(),
        prevents: format!("the failure {statement} prevents"),
        scope,
        stage,
        origin_review_id: None,
        origin_findings: Vec::new(),
        why_proposed: None,
        note: None,
    }
}

/// Seed one rule of every interesting scope and stage.
fn seed(store: &Store) {
    for new in [
        rule(
            "a rule cites a set of findings",
            RuleScope::Global,
            RuleStage::Active,
        ),
        rule(
            "every refusal names what it would have accepted",
            RuleScope::Global,
            RuleStage::Ci,
        ),
        rule(
            "the store is the only code that opens the database",
            RuleScope::Repo("devergehq/review-desk".to_string()),
            RuleStage::Active,
        ),
        rule(
            "a subcommand group lives in its own module",
            RuleScope::Repo("devergehq/review-desk".to_string()),
            RuleStage::Lint,
        ),
        rule(
            "a composable is never called from a store",
            RuleScope::Repo("devergehq/allele".to_string()),
            RuleStage::Active,
        ),
        rule(
            "a proposed rule is not yet a rule",
            RuleScope::Repo("devergehq/review-desk".to_string()),
            RuleStage::Proposed,
        ),
        rule(
            "a retired rule no longer is",
            RuleScope::Repo("devergehq/review-desk".to_string()),
            RuleStage::Retired,
        ),
        rule(
            "a retired global rule is also out",
            RuleScope::Global,
            RuleStage::Retired,
        ),
    ] {
        store.create_rule(new).expect("seed rule");
    }
}

/// The statements `rules list --repo` printed, as a JSON document.
fn statements(document: &serde_json::Value) -> Vec<String> {
    document["rules"]
        .as_array()
        .expect("rules")
        .iter()
        .map(|rule| rule["statement"].as_str().expect("statement").to_string())
        .collect()
}

#[test]
fn the_rules_for_a_repository_are_the_global_ones_and_its_own() {
    let desk = Desk::new();
    seed(&desk.store());

    let document = desk.json(&["rules", "list", "--repo", "devergehq/review-desk"]);

    assert_eq!(
        statements(&document),
        [
            // Global first, then the repository's own.
            "a rule cites a set of findings",
            "every refusal names what it would have accepted",
            "the store is the only code that opens the database",
            "a subcommand group lives in its own module",
        ]
    );
    assert_eq!(document["repo"], "devergehq/review-desk");
}

#[test]
fn another_repositorys_rules_are_left_out() {
    let desk = Desk::new();
    seed(&desk.store());

    let mine = statements(&desk.json(&["rules", "list", "--repo", "devergehq/review-desk"]));
    let theirs = statements(&desk.json(&["rules", "list", "--repo", "devergehq/allele"]));

    assert!(
        !mine.contains(&"a composable is never called from a store".to_string()),
        "another repository's rule must not apply here"
    );
    assert!(theirs.contains(&"a composable is never called from a store".to_string()));
    // And both still see the global ones.
    for statements in [&mine, &theirs] {
        assert!(statements.contains(&"a rule cites a set of findings".to_string()));
    }
}

#[test]
fn only_rules_in_force_are_listed() {
    let desk = Desk::new();
    seed(&desk.store());

    let document = desk.json(&["rules", "list", "--repo", "devergehq/review-desk"]);
    let listed = statements(&document);

    for out_of_force in [
        "a proposed rule is not yet a rule",
        "a retired rule no longer is",
        "a retired global rule is also out",
    ] {
        assert!(
            !listed.contains(&out_of_force.to_string()),
            "{out_of_force} is not in force and must not be listed"
        );
    }

    for stage in document["rules"].as_array().expect("rules") {
        let stage = stage["stage"].as_str().expect("stage");
        assert!(
            ["active", "lint", "ci"].contains(&stage),
            "{stage} is not a stage at which a rule is in force"
        );
    }
}

#[test]
fn a_repository_with_no_rules_is_still_answered() {
    let desk = Desk::new();
    // The database has to exist for the command to read it, and nothing else is seeded.
    drop(desk.store());

    let document = desk.json(&["rules", "list", "--repo", "devergehq/nothing-learned-yet"]);
    assert_eq!(document["rules"].as_array().expect("rules").len(), 0);

    let plain = desk.run(&["rules", "list", "--repo", "devergehq/nothing-learned-yet"]);
    assert_eq!(plain, "no rules in force for devergehq/nothing-learned-yet");
}

// -- the rulebook -----------------------------------------------------------------

/// A stand-in `rulebook` that records what it was asked and prints `answer`.
fn fake_rulebook(desk: &Desk, answer: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(desk.dir().join("answer"), answer).expect("the answer");
    let path = desk.dir().join("rulebook");
    let script = "#!/bin/sh\ncd \"$(dirname \"$0\")\"\nfor a in \"$@\"; do echo \"$a\"; done > asked\ncat answer\n";
    std::fs::write(&path, script).expect("the script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("executable");
    path
}

fn asked(desk: &Desk) -> Vec<String> {
    let asked = std::fs::read_to_string(desk.dir().join("asked")).expect("it was asked");
    asked.lines().map(str::to_string).collect()
}

const ONE_RULE: &str = r#"{"rules":[{"id":7,"key":"R7","statement":"Fix every copy",
    "prevents":"a sibling left broken","scope":"everywhere","stages":["review"]}],"unsigned":[]}"#;

#[test]
fn the_rules_come_from_the_rulebook_when_there_is_one() {
    let desk = Desk::new();
    drop(desk.store());
    let book = fake_rulebook(&desk, ONE_RULE);
    let list = ["rules", "list", "--repo", "Acme/Portal"];

    let run = |json: bool| {
        let mut command = desk.command();
        command.env("REVIEW_DESK_RULEBOOK", &book).args(list);
        if json {
            command.arg("--json");
        }
        String::from_utf8(command.assert().success().get_output().stdout.clone()).expect("text")
    };

    let plain = run(false);
    assert!(
        plain.starts_with("R7 everywhere — Fix every copy"),
        "{plain}"
    );
    assert!(plain.contains("rulebook applied|hindered"), "{plain}");
    assert_eq!(
        asked(&desk),
        ["--json", "for", "--", "acme/portal", "review"]
    );

    let document: serde_json::Value = serde_json::from_str(&run(true)).expect("one document");
    assert_eq!(document["source"], "rulebook");
    assert_eq!(document["rules"][0]["key"], "R7");
    assert!(
        document["rules"][0]["id"].is_null(),
        "a rulebook number must not be offered as this record's rule_id: {document}"
    );
}

#[test]
fn rules_kept_here_are_not_lost_when_the_rulebook_answers() {
    let desk = Desk::new();
    seed(&desk.store());
    let book = fake_rulebook(&desk, ONE_RULE);
    desk.command()
        .env("REVIEW_DESK_RULEBOOK", &book)
        .args(["rules", "list", "--repo", "devergehq/allele"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Fix every copy"))
        .stdout(predicates::str::contains(
            "a composable is never called from a store",
        ));
}

#[test]
fn a_rulebook_that_fails_is_not_read_as_no_rules() {
    let desk = Desk::new();
    drop(desk.store());
    for answer in [r#"{"error":"written by a newer version"}"#, "not json"] {
        let book = fake_rulebook(&desk, answer);
        desk.command()
            .env("REVIEW_DESK_RULEBOOK", &book)
            .args(["rules", "list", "--repo", "acme/portal"])
            .assert()
            .failure()
            .stderr(predicates::str::contains("cannot read the rulebook"));
    }
}

#[test]
fn a_rule_is_proposed_from_findings_on_two_pull_requests() {
    let desk = Desk::new();
    let finding = |pr: &str, claim: &str| {
        let review = common::open_review(&desk, "acme/portal", pr, "abc1234");
        let file = desk.write_file(
            "finding.json",
            &format!(r#"{{"lens":"sibling diff","severity":"should","claim":"{claim}"}}"#),
        );
        let file = file.to_str().expect("a path").to_string();
        let seq = desk.run(&["finding", "add", "--review", &review, "--file", &file]);
        format!("{review}/{seq}")
    };
    let (one, two) = (
        finding("41", "left one copy"),
        finding("42", "left another"),
    );
    let same_pull = one.clone();
    let book = fake_rulebook(&desk, r#"{"message":"Proposed as R1.","similar":[]}"#);

    let propose = |findings: [&str; 2]| {
        let mut command = desk.command();
        command.env("REVIEW_DESK_RULEBOOK", &book).args([
            "rules",
            "propose",
            "--statement=-Fix every copy",
            "--prevents",
            "p",
            "--stages",
            "build,review",
            "--scope",
            "acme/portal",
        ]);
        for finding in findings {
            command.args(["--finding", finding]);
        }
        command.assert()
    };

    propose([&one, &same_pull])
        .failure()
        .stderr(predicates::str::contains("at least two pull requests"));
    propose([&one, "nonsense"]).failure();
    propose([&one, "999/1"]).failure();
    assert!(
        !desk.dir().join("asked").exists(),
        "nothing refused here reaches the rulebook"
    );

    propose([&one, &two])
        .success()
        .stdout(predicates::str::contains("Proposed as R1."));
    let asked = asked(&desk);
    assert!(
        asked.contains(&"--statement=-Fix every copy".to_string()),
        "{asked:?}"
    );
    assert!(
        asked.contains(&format!(
            "--evidence=acme/portal#41 | left one copy (Review Desk finding {one})"
        )),
        "{asked:?}"
    );
}
