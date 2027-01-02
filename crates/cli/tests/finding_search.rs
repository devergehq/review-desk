//! `finding search` and the tool `review_search`, which answer with the same document.

mod common;

use common::{open_review, Desk};
use review_desk_store::{
    Actor, Decision, FindingDecision, NewDraft, NewRule, RuleScope, RuleStage,
};
use serde_json::{json, Value};

/// Add a finding to a review of this pull request, and hand back the review's id.
fn with_finding(desk: &Desk, repo: &str, pr: &str, finding: Value) -> i64 {
    let id = open_review(desk, repo, pr, "aaaa111").parse().expect("id");
    let finding = serde_json::from_value(finding).expect("a finding");
    desk.store().add_finding(id, finding).expect("added");
    id
}

fn a_finding(title: &str) -> Value {
    json!({ "lens": "correctness", "severity": "should", "title": title, "claim": "It is\nso." })
}

/// What the tool answers, and whether it refused.
fn tool(desk: &Desk, given: Value) -> (String, bool) {
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "review_search", "arguments": given } });
    let output = desk
        .command()
        .arg("mcp")
        .write_stdin(format!("{message}\n"))
        .assert()
        .success();
    let answer: Value = serde_json::from_slice(&output.get_output().stdout).expect("JSON");
    let result = &answer["result"];
    (
        result["content"][0]["text"].as_str().unwrap().to_string(),
        result["isError"].as_bool().unwrap(),
    )
}

#[test]
fn a_result_names_the_pull_request_the_finding_the_rule_and_what_became_of_it() {
    let desk = Desk::new();
    let mut ruled = a_finding("The retry has no key");
    ruled["rule"] = json!("R7");
    ruled["why_it_matters"] = json!("The oven is charged twice.");
    let first = with_finding(&desk, "acme/bakery", "3", ruled);
    let second = with_finding(
        &desk,
        "acme/harbour",
        "8",
        json!({ "lens": "a", "severity": "nit", "claim": "A retry\nnever ends.",
                "disposition": "held_back", "disposition_reason": "small" }),
    );
    let store = desk.store();
    store
        .put_draft(first, NewDraft::ready("The retry has no key."))
        .expect("a draft");
    let keep = Decision::of(FindingDecision::Keep);
    store
        .decide_finding(first, 1, &keep, Actor::Developer)
        .expect("kept");

    let found = desk.json(&["finding", "search", "retry"]);
    assert_eq!(
        found,
        json!({
            "reviews_searched": 2,
            "findings": [
                { "repo": "acme/harbour", "pr": 8, "review": second, "round": 1, "finding": 1,
                  "rule": null, "severity": "nit", "title": "A retry\nnever ends.",
                  "disposition": "held_back", "became": "new", "user_decided": null },
                { "repo": "acme/bakery", "pr": 3, "review": first, "round": 1, "finding": 1,
                  "rule": "R7", "severity": "should", "title": "The retry has no key",
                  "disposition": "in_draft", "became": "new", "user_decided": "kept" },
            ],
        })
    );
    assert_eq!(
        desk.run(&["finding", "search", "retry"]),
        format!(
            "acme/harbour#8 {second}/1 - nit new, held_back — A retry never ends.\n\
             acme/bakery#3 {first}/1 R7 should new, developer: kept — The retry has no key\n\
             2 found in 2 reviews"
        )
    );

    // The tool gives the same, and narrows the same way.
    let (text, failed) = tool(&desk, json!({ "words": "retry" }));
    assert!(!failed, "{text}");
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), found);
    for (given, command) in [
        (
            json!({ "words": "key retry", "repo": "Acme/Bakery", "rule": "R7" }),
            &["key retry", "--repo", "Acme/Bakery", "--rule", "R7"][..],
        ),
        (json!({ "rule": "R7" }), &["--rule", "R7"][..]),
    ] {
        let by_command = desk.json(&[&["finding", "search"], command].concat());
        assert_eq!(by_command["findings"].as_array().unwrap().len(), 1);
        assert_eq!(by_command["findings"][0]["review"], first);
        let (text, _) = tool(&desk, given);
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), by_command);
    }
}

#[test]
fn an_empty_answer_says_how_much_was_searched_and_to_try_other_words() {
    let desk = Desk::new();
    with_finding(&desk, "acme/bakery", "3", a_finding("The retry has no key"));
    open_review(&desk, "acme/harbour", "8", "aaaa111");

    let said = desk.run(&["finding", "search", "nobody"]);
    assert!(said.starts_with("No finding fits, in 2 reviews."), "{said}");
    assert!(said.contains("try fewer or others"), "{said}");
    let said = desk.run(&["finding", "search", "nobody", "--repo", "Acme/Bakery"]);
    assert!(said.contains("in 1 review of acme/bakery."), "{said}");

    let said = desk.run(&["finding", "search", "--rule", "R7"]);
    assert_eq!(said, "No finding fits, in 2 reviews.");

    let found = desk.json(&["finding", "search", "nobody"]);
    assert_eq!(found["reviews_searched"], 2);
    assert_eq!(found["findings"], json!([]));
    let (text, failed) = tool(&desk, json!({ "words": "nobody" }));
    assert!(!failed, "{text}");
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), found);
}

#[test]
fn a_rule_of_this_record_is_named_as_the_list_and_the_page_show_it() {
    let desk = Desk::new();
    with_finding(&desk, "acme/bakery", "3", a_finding("The retry has no key"));
    // `7` and `R-7` are a rule of this record, and R7 is one of the rulebook.
    for name in ["7", "R-7"] {
        let said = desk.refused_json(&["finding", "search", "retry", "--rule", name]);
        assert_eq!(said["error"]["code"], "not_found", "{said}");
    }
    let found = desk.json(&["finding", "search", "retry", "--rule", "R7"]);
    assert_eq!(found["findings"], json!([]));

    let rule = NewRule {
        statement: "Give every retry a key".to_string(),
        prevents: "a second charge".to_string(),
        scope: RuleScope::Global,
        stage: RuleStage::Active,
        origin_review_id: None,
        origin_findings: Vec::new(),
        why_proposed: None,
        note: None,
    };
    let rule = desk.store().create_rule(rule).expect("a rule").id;
    let mut ruled = a_finding("The label has no key");
    ruled["rule_id"] = json!(rule);
    let id = with_finding(&desk, "acme/harbour", "8", ruled);
    for name in [rule.to_string(), format!("R-{rule}")] {
        let found = desk.json(&["finding", "search", "--rule", &name]);
        assert_eq!(found["findings"].as_array().unwrap().len(), 1, "{found}");
        assert_eq!(found["findings"][0]["review"], id);
        assert_eq!(found["findings"][0]["rule"], rule.to_string());
    }
}

#[test]
fn a_search_for_nothing_is_refused_by_both() {
    let desk = Desk::new();
    with_finding(&desk, "acme/bakery", "3", a_finding("The retry has no key"));
    for given in [&["--repo", "acme/bakery"][..], &[""], &["", "--rule", "R7"]] {
        desk.refused_json(&[&["finding", "search"], given].concat());
    }
    for given in [
        json!({}),
        json!({ "repo": "acme/bakery" }),
        json!({ "words": " " }),
    ] {
        let (text, failed) = tool(&desk, given);
        assert!(failed && text.contains("at least one word"), "{text}");
    }
}
