//! Evidence runs — DEV-1549. The two documents are Locus's synthetic examples, copied from
//! its `evidence-run` skill; the app they describe is invented.

mod common;

use std::path::PathBuf;

use common::{new_review, posted, temp_store};
use review_desk_store::evidence::{find_secrets, SCHEMA};
use review_desk_store::{
    sha256_hex, EvidenceDecision, EvidenceScope, NewEvidenceRun, Store, StoreError,
};
use serde_json::Value;
use tempfile::TempDir;

const RUN_1: &str = include_str!("fixtures/evidence/synthetic.run-1.evidence.json");
const RUN_2: &str = include_str!("fixtures/evidence/synthetic.evidence.json");
const HEAD_1: &str = "9803f33";
const HEAD_2: &str = "9cf7e93";

fn run(document: &str, dir: &TempDir) -> NewEvidenceRun {
    NewEvidenceRun {
        document: document.to_string(),
        artifact_url: None,
        dir: dir.path().to_path_buf(),
    }
}

/// A run with one change made to it, as text.
fn changed(document: &str, change: impl FnOnce(&mut Value)) -> String {
    let mut value: Value = serde_json::from_str(document).unwrap();
    change(&mut value);
    value.to_string()
}

fn review_at(store: &Store, head: &str) -> i64 {
    store
        .create_review(new_review("example/larder", 42, head, 1))
        .unwrap()
        .id
}

#[test]
fn both_examples_are_recorded_whole_and_counted() {
    let (dir, store) = temp_store();
    let review = review_at(&store, HEAD_1);
    let first = store.put_evidence_run(review, &run(RUN_1, &dir)).unwrap();
    assert_eq!((first.run_n, first.scope), (1, EvidenceScope::Full));
    assert_eq!(store.evidence_document(review, 1).unwrap(), RUN_1);

    // The round was never posted, so the push moves its head and run 2 joins run 1 on it.
    store.open_review("example/larder", 42, HEAD_2).unwrap();
    let second = store.put_evidence_run(review, &run(RUN_2, &dir)).unwrap();
    assert_eq!((second.run_n, second.scope), (2, EvidenceScope::Surgical));
    assert_eq!(store.evidence_document(review, 2).unwrap(), RUN_2);

    assert_eq!(second.decision, EvidenceDecision::ReadyWithFixes);
    assert_eq!((second.criteria_met, second.criteria_total), (4, 4));
    assert_eq!(
        (second.rows_met, second.rows_total, second.rows_not_run),
        (7, 9, 0)
    );
    assert_eq!((second.drifts, second.evidence_total), (4, 48));
    assert_eq!(second.artifact_url, None);

    let held: Vec<i64> = store
        .list_evidence_runs(review)
        .unwrap()
        .iter()
        .map(|r| r.run_n)
        .collect();
    assert_eq!(held, [2, 1], "newest first");
    assert_eq!(store.get_evidence_run(review, None).unwrap(), second);
}

#[test]
fn a_run_at_another_head_is_refused_and_an_abbreviated_one_is_not() {
    let (dir, store) = temp_store();
    let review = review_at(&store, "9803f33aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    assert!(matches!(
        store.put_evidence_run(review, &run(RUN_2, &dir)),
        Err(StoreError::EvidenceOffHead { .. })
    ));
    assert!(store.list_evidence_runs(review).unwrap().is_empty());
    store.put_evidence_run(review, &run(RUN_1, &dir)).unwrap();
}

#[test]
fn the_same_run_replaces_its_row_and_an_older_one_is_refused() {
    let (dir, store) = temp_store();
    let review = review_at(&store, HEAD_2);
    store.put_evidence_run(review, &run(RUN_2, &dir)).unwrap();

    let again = changed(RUN_2, |d| d["verdict"]["headline"] = "Said again".into());
    store.put_evidence_run(review, &run(&again, &dir)).unwrap();
    let held = store.list_evidence_runs(review).unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].headline, "Said again");

    let older = changed(RUN_1, |d| d["run"]["head_sha"] = HEAD_2.into());
    assert!(matches!(
        store.put_evidence_run(review, &run(&older, &dir)),
        Err(StoreError::OlderEvidenceRun {
            found: 1,
            newest: 2,
            ..
        })
    ));
    assert_eq!(store.list_evidence_runs(review).unwrap(), held);
}

#[test]
fn the_next_round_counts_its_runs_from_its_own() {
    let (dir, store) = temp_store();
    let first = review_at(&store, HEAD_1);
    store.put_evidence_run(first, &run(RUN_1, &dir)).unwrap();
    posted(&store, first);
    let second = store
        .open_review("example/larder", 42, HEAD_2)
        .unwrap()
        .review
        .id;
    assert_ne!(first, second);
    assert!(store.list_evidence_runs(second).unwrap().is_empty());
    store.put_evidence_run(second, &run(RUN_2, &dir)).unwrap();
}

#[test]
fn a_document_off_the_contract_is_refused_naming_where() {
    let (dir, store) = temp_store();
    let review = review_at(&store, HEAD_1);
    let cases: [(&str, String); 5] = [
        (
            "$.schema",
            changed(RUN_1, |d| d["schema"] = "evidence-run/v2".into()),
        ),
        (
            "$.matrix[0].status",
            changed(RUN_1, |d| d["matrix"][0]["status"] = "fine".into()),
        ),
        ("$", changed(RUN_1, |d| d["extra"] = 1.into())),
        (
            "$.runs[0].n",
            changed(RUN_1, |d| d["runs"][0]["n"] = 2.into()),
        ),
        ("$", "not json".to_string()),
    ];
    for (wanted, document) in cases {
        match store.put_evidence_run(review, &run(&document, &dir)) {
            Err(StoreError::NotTheEvidenceContract { at, .. }) => assert_eq!(at, wanted),
            other => panic!("{wanted}: {other:?}"),
        }
    }
    assert!(store.list_evidence_runs(review).unwrap().is_empty());
}

#[test]
fn a_secret_is_refused_by_its_path_and_never_repeated() {
    let (dir, store) = temp_store();
    let review = review_at(&store, HEAD_1);
    let token = "Bearer not-a-real-token-000";
    let leaky = changed(RUN_1, |d| {
        d["evidence"][0]["http"]["request"]["headers"]["Authorization"] = token.into()
    });
    let error = store
        .put_evidence_run(review, &run(&leaky, &dir))
        .unwrap_err();
    let said = error.to_string();
    assert_eq!(error.code(), "secret_in_evidence");
    assert!(
        said.contains("$.evidence[0].http.request.headers.Authorization"),
        "{said}"
    );
    assert!(!said.contains("not-a-real"), "{said}");
    assert!(store.list_evidence_runs(review).unwrap().is_empty());

    // A fault in the schema quotes the value at fault, so the secret has to be found first.
    let both = changed(RUN_1, |d| d["matrix"][0]["status"] = token.into());
    let said = store
        .put_evidence_run(review, &run(&both, &dir))
        .unwrap_err()
        .to_string();
    assert!(!said.contains("not-a-real"), "{said}");
}

#[test]
fn the_secret_rules_agree_with_locus() {
    // Written by running Locus's `evidence_common.find_secrets` over each value.
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/evidence/secret-cases.json")).unwrap();
    for case in &cases {
        let mut wanted: Vec<(String, String)> = case["found"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                (
                    f["at"].as_str().unwrap().into(),
                    f["what"].as_str().unwrap().into(),
                )
            })
            .collect();
        let mut found: Vec<(String, String)> = find_secrets(&case["value"])
            .into_iter()
            .map(|f| (f.at, f.what))
            .collect();
        // The order of an object's keys is not part of the answer.
        wanted.sort();
        found.sort();
        assert_eq!(found, wanted, "{}", case["name"]);
    }
}

#[test]
fn the_page_address_is_https_and_the_flag_wins() {
    let (dir, store) = temp_store();
    let review = review_at(&store, HEAD_1);
    let named = changed(RUN_1, |d| {
        d["run"]["artifact_url"] = "https://a.test/doc".into()
    });
    let held = store.put_evidence_run(review, &run(&named, &dir)).unwrap();
    assert_eq!(held.artifact_url.as_deref(), Some("https://a.test/doc"));

    let mut given = run(&named, &dir);
    given.artifact_url = Some("https://a.test/flag".to_string());
    let held = store.put_evidence_run(review, &given).unwrap();
    assert_eq!(held.artifact_url.as_deref(), Some("https://a.test/flag"));

    given.artifact_url = Some("javascript:alert(1)".to_string());
    assert!(store.put_evidence_run(review, &given).is_err());
    given.artifact_url = None;
    given.dir = PathBuf::from("/no/such/directory");
    assert!(store.put_evidence_run(review, &given).is_err());
}

#[test]
fn the_vendored_schema_is_the_one_the_readme_pins() {
    let readme = include_str!("../../../contract/README.md");
    let sha = sha256_hex(SCHEMA.as_bytes());
    assert!(
        readme.contains(&sha),
        "contract/evidence-run.v1.schema.json is {sha}, which contract/README.md does not pin. \
         Vendor it again from Locus and pin the new hash, rather than editing the copy"
    );
}

/* ------------------------------ a finding's evidence ------------------------------ */

fn a_finding(store: &Store, review: i64, evidence_ids: &[&str]) -> Result<i64, StoreError> {
    store
        .add_finding(
            review,
            review_desk_store::NewFinding {
                lens: "the run".to_string(),
                claim: "the expired-code message is generic".to_string(),
                evidence_ids: evidence_ids.iter().map(|id| id.to_string()).collect(),
                ..Default::default()
            },
        )
        .map(|finding| finding.seq)
}

#[test]
fn a_finding_cites_only_items_the_run_holds() {
    let (dir, store) = temp_store();
    let review = review_at(&store, HEAD_1);

    // With no run there is nothing to cite.
    let refused = a_finding(&store, review, &["E-1"]).unwrap_err();
    assert_eq!(refused.code(), "unknown_parent", "{refused}");

    store.put_evidence_run(review, &run(RUN_1, &dir)).unwrap();
    for bad in [&["E-9999"][..], &["12"], &["E-1", "E-1"], &["E-"]] {
        assert!(
            a_finding(&store, review, bad).is_err(),
            "{bad:?} was accepted"
        );
    }
    // Nothing half-written by a refusal.
    assert!(store.list_findings(review).unwrap().is_empty());

    let seq = a_finding(&store, review, &["E-3", "E-1"]).unwrap();
    assert_eq!(
        store.get_finding(review, seq).unwrap().evidence_ids,
        ["E-3", "E-1"]
    );
    assert_eq!(
        store.list_findings(review).unwrap()[0].evidence_ids,
        ["E-3", "E-1"]
    );

    let edited = store
        .set_finding_evidence_ids(review, seq, &["E-2".to_string()])
        .unwrap();
    assert_eq!(edited.evidence_ids, ["E-2"]);
    assert!(store
        .set_finding_evidence_ids(review, seq, &[])
        .unwrap()
        .evidence_ids
        .is_empty());
}

#[test]
fn a_carried_finding_keeps_its_evidence_and_the_next_round_still_resolves_it() {
    let (dir, store) = temp_store();
    let first = review_at(&store, HEAD_1);
    store.put_evidence_run(first, &run(RUN_1, &dir)).unwrap();
    let seq = a_finding(&store, first, &["E-2"]).unwrap();
    posted(&store, first);

    let second = store
        .open_review("example/larder", 42, HEAD_2)
        .unwrap()
        .review
        .id;
    assert_ne!(first, second, "a posted round is followed by a new one");
    let carried = store
        .carry_finding(
            first,
            second,
            seq,
            &review_desk_store::FindingCarry {
                status: review_desk_store::RoundStatus::StillOpen,
                by: review_desk_store::DecidedBy::Agent,
                checked: None,
                commit: None,
            },
        )
        .unwrap();
    assert_eq!(carried.evidence_ids, ["E-2"]);

    // Round 2 has no run of its own: round 1's is what it is drawn with, stale.
    let evidence = store
        .review_evidence(second)
        .unwrap()
        .expect("round 1's run");
    assert_eq!((evidence.run.review_id, evidence.stale), (first, true));
    assert!(store
        .set_finding_evidence_ids(second, seq, &["E-1".to_string()])
        .is_ok());
}

/// The stale banner's rows and flows are what `rerun.py plan` would repeat, on every change
/// set the fixture holds — its output, recorded from Locus at 92e6613.
#[test]
fn the_rerun_plan_agrees_with_locus() {
    let cases: Value =
        serde_json::from_str(include_str!("fixtures/evidence/rerun-plan-cases.json")).unwrap();
    let document: Value = serde_json::from_str(RUN_2).unwrap();
    let strings = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item.as_str().unwrap().to_string())
            .collect()
    };
    for case in cases["cases"].as_array().unwrap() {
        let changed = strings(&case["changed"]);
        let plan = review_desk_store::evidence::rerun_plan(&document, &changed);
        assert_eq!(plan.rows, strings(&case["rows"]), "rows for {changed:?}");
        assert_eq!(plan.flows, strings(&case["flows"]), "flows for {changed:?}");
    }
}
