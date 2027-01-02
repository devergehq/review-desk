//! Searching the findings of every review: what is found, what is left out, and that nothing
//! is written.

mod common;

use common::{db_path, new_review, temp_store};
use review_desk_store::{
    DecidedBy, FindingCarry, FindingSearch, FoundFindings, NamedRule, NewFinding, NewRule,
    RoundStatus, RuleScope, RuleStage, Store, StoreError,
};
use serde_json::json;

fn finding(title: Option<&str>, claim: &str) -> NewFinding {
    serde_json::from_value(json!({
        "lens": "correctness", "severity": "should", "title": title, "claim": claim,
    }))
    .expect("a finding")
}

/// A review of its own pull request, with these findings.
fn review(store: &Store, repo: &str, pr: i64, findings: Vec<NewFinding>) -> i64 {
    let id = store
        .create_review(new_review(repo, pr, "aaaa111", 1))
        .expect("a review")
        .id;
    for one in findings {
        store.add_finding(id, one).expect("a finding");
    }
    id
}

fn words(words: &str) -> FindingSearch {
    FindingSearch {
        words: Some(words.to_string()),
        ..Default::default()
    }
}

fn search(store: &Store, search: FindingSearch) -> FoundFindings {
    store.search_findings(&search).expect("an answer")
}

/// What was found, as review and finding numbers.
fn numbers(found: &FoundFindings) -> Vec<(i64, i64)> {
    found
        .findings
        .iter()
        .map(|one| (one.finding.review_id, one.finding.seq))
        .collect()
}

#[test]
fn all_the_words_are_in_the_title_or_the_claim() {
    let (_dir, store) = temp_store();
    let oven = review(
        &store,
        "acme/bakery",
        3,
        vec![
            finding(Some("The Retry has no key"), "The oven is charged twice."),
            finding(None, "A retry never ends."),
            finding(Some("A label is cut"), "100% of the Ärmel is hidden."),
        ],
    );
    let ship = review(
        &store,
        "acme/harbour",
        8,
        vec![finding(None, "The OVEN retries without a key.")],
    );

    // Across title and claim, in every repository, newest review first.
    let found = search(&store, words("oven key"));
    assert_eq!(numbers(&found), [(ship, 1), (oven, 1)]);
    assert_eq!(found.findings[0].repo, "acme/harbour");
    assert_eq!(found.findings[0].pr, 8);
    assert_eq!(found.findings[0].round, 1);

    assert_eq!(numbers(&search(&store, words("RETR"))).len(), 3);
    assert_eq!(numbers(&search(&store, words("ärmel"))), [(oven, 3)]);
    // Neither is a wildcard.
    assert_eq!(numbers(&search(&store, words("%"))), [(oven, 3)]);
    assert_eq!(numbers(&search(&store, words("_"))), []);
}

#[test]
fn an_empty_answer_says_how_many_reviews_were_searched() {
    let (_dir, store) = temp_store();
    review(&store, "acme/bakery", 3, vec![finding(None, "A retry.")]);
    review(&store, "acme/bakery", 4, vec![]);
    review(&store, "acme/harbour", 8, vec![]);

    let found = search(&store, words("nobody wrote this"));
    assert_eq!((found.findings.len(), found.reviews_searched), (0, 3));
    for (repo, reviews) in [(" Acme/Bakery ", 2), ("acme/harbour", 1), ("acme/other", 0)] {
        let found = search(
            &store,
            FindingSearch {
                repo: Some(repo.to_string()),
                ..words("retry")
            },
        );
        assert_eq!(found.reviews_searched, reviews, "{repo}");
        assert_eq!(found.findings.len(), usize::from(reviews == 2), "{repo}");
    }
}

#[test]
fn a_rule_narrows_it_wherever_the_rule_is_kept() {
    let (_dir, store) = temp_store();
    let here = store
        .create_rule(NewRule {
            statement: "Give every retry a key".to_string(),
            prevents: "a second charge".to_string(),
            scope: RuleScope::Global,
            stage: RuleStage::Active,
            origin_review_id: None,
            origin_findings: Vec::new(),
            why_proposed: None,
            note: None,
        })
        .expect("a rule")
        .id;
    let under = |rule: Option<&str>, rule_id: Option<i64>| NewFinding {
        rule: rule.map(str::to_string),
        rule_id,
        ..finding(None, "A retry.")
    };
    let id = review(
        &store,
        "acme/bakery",
        3,
        vec![
            under(Some("R1"), None),
            under(None, Some(here)),
            under(None, None),
            under(Some("R11"), None),
        ],
    );
    let by = |rule: NamedRule, with: Option<&str>| {
        numbers(&search(
            &store,
            FindingSearch {
                words: with.map(str::to_string),
                rule: Some(rule),
                repo: None,
            },
        ))
    };
    // `here` is 1, and is not R1.
    assert_eq!(here, 1);
    let key = |key: &str| NamedRule::InTheRulebook(key.to_string());
    assert_eq!(by(key("R1"), None), [(id, 1)]);
    assert_eq!(by(key("r1"), Some("retry")), [(id, 1)]);
    assert_eq!(by(key("R1"), Some("harbour")), []);
    assert_eq!(by(NamedRule::Here(here), None), [(id, 2)]);

    // A number this record does not have is no empty answer.
    let missing = store.search_findings(&FindingSearch {
        rule: Some(NamedRule::Here(99)),
        ..Default::default()
    });
    assert!(
        matches!(missing, Err(StoreError::NotFound { .. })),
        "{missing:?}"
    );
}

#[test]
fn a_finding_of_several_rounds_comes_once_as_it_stands_in_the_newest() {
    let (_dir, store) = temp_store();
    let round = |n: i64| {
        store
            .create_review(new_review("acme/bakery", 3, &format!("aaaa11{n}"), n))
            .expect("a round")
            .id
    };
    let first = round(1);
    for claim in ["The retry has no key.", "The retry never ends."] {
        store
            .add_finding(first, finding(None, claim))
            .expect("added");
    }
    let (second, third) = (round(2), round(3));
    let carry = |from: i64, into: i64, seq: i64, status: RoundStatus| {
        let carry = FindingCarry {
            status,
            by: DecidedBy::Agent,
            checked: None,
            commit: None,
        };
        store
            .carry_finding(from, into, seq, &carry)
            .expect("carried");
    };
    carry(first, second, 1, RoundStatus::StillOpen);
    carry(second, third, 1, RoundStatus::Fixed);
    // Both from the first round, which is a chain too.
    carry(first, second, 2, RoundStatus::StillOpen);
    carry(first, third, 2, RoundStatus::Withdrawn);

    let found = search(&store, words("retry"));
    assert_eq!(numbers(&found), [(third, 1), (third, 2)]);
    assert_eq!(found.findings[0].finding.round_status, RoundStatus::Fixed);
    assert_eq!(found.findings[0].round, 3);
    assert_eq!(found.reviews_searched, 3);
}

/// Before migration 7 each round counted from 1, so the same number can be another finding.
#[test]
fn two_findings_with_one_number_and_no_link_are_both_found() {
    let (dir, store) = temp_store();
    let first = review(&store, "acme/bakery", 3, vec![finding(None, "A retry.")]);
    let second = store
        .create_review(new_review("acme/bakery", 3, "bbbb222", 2))
        .expect("round 2")
        .id;
    store
        .add_finding(second, finding(None, "Another retry."))
        .expect("added");
    rusqlite::Connection::open(db_path(&dir))
        .expect("the file")
        .execute("UPDATE findings SET seq = 1 WHERE review_id = ?1", [second])
        .expect("numbered as it was then");

    let found = search(&store, words("retry"));
    assert_eq!(numbers(&found), [(second, 1), (first, 1)]);
}

#[test]
fn what_was_dismissed_or_suppressed_is_searched_too() {
    let (_dir, store) = temp_store();
    let held = NewFinding {
        disposition: review_desk_store::Disposition::Suppressed,
        disposition_reason: Some("small".to_string()),
        ..finding(None, "A retry.")
    };
    let id = review(&store, "acme/bakery", 3, vec![held]);
    store.dismiss_review(id, "not ours").expect("dismissed");
    let found = search(&store, words("retry"));
    assert_eq!(
        (numbers(&found), found.reviews_searched),
        (vec![(id, 1)], 1)
    );
}

#[test]
fn a_search_for_nothing_is_refused() {
    let (_dir, store) = temp_store();
    review(&store, "acme/bakery", 3, vec![finding(None, "A retry.")]);
    let rule = |key: &str| Some(NamedRule::InTheRulebook(key.to_string()));
    for (nothing, field) in [
        (FindingSearch::default(), "words"),
        (words("  "), "words"),
        (
            FindingSearch {
                repo: Some("acme/bakery".to_string()),
                ..Default::default()
            },
            "words",
        ),
        (
            FindingSearch {
                rule: rule("R7"),
                ..words("")
            },
            "words",
        ),
        (
            FindingSearch {
                rule: rule(" "),
                ..words("retry")
            },
            "rule",
        ),
        (
            FindingSearch {
                repo: Some("bakery".to_string()),
                ..words("retry")
            },
            "repo",
        ),
    ] {
        match store.search_findings(&nothing) {
            Err(StoreError::InvalidValue { field: named, .. }) => {
                assert_eq!(named, field, "{nothing:?}")
            }
            other => panic!("{nothing:?} gave {other:?}"),
        }
    }
}

#[test]
fn a_search_changes_no_row() {
    let (dir, store) = temp_store();
    let path = db_path(&dir);
    review(&store, "acme/bakery", 3, vec![finding(None, "A retry.")]);
    let before = common::dump(&path);
    for (given, count) in [("retry", 1), ("nothing", 0)] {
        assert_eq!(search(&store, words(given)).findings.len(), count);
    }
    assert_eq!(before, common::dump(&path), "a search wrote something");
}
