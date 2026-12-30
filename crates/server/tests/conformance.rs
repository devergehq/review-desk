//! Every response this server actually serves, validated against `contract/openapi.yaml`.
//!
//! The contract is the agreement between this server and the dashboard, and an agreement
//! nothing checks is a document. So the schemas are read from the contract file itself —
//! not transcribed into Rust types, which would only check the server against my reading
//! of it — and each response is validated against the schema the operation declares.
//!
//! `openapi.yaml` is OpenAPI 3.1, whose schema objects *are* JSON Schema 2020-12, so a
//! schema can be validated as it stands: the whole document is handed to the validator
//! with a `$ref` at its root, which is what lets `#/components/schemas/...` resolve.
//!
//! **The validator is itself under test.** `a_wrong_body_fails_validation` exists because
//! a conformance test that silently validates nothing — an unresolved `$ref`, a schema
//! that ignores `required` — passes every time and means nothing.

mod common;

use jsonschema::Validator;
use serde_json::{json, Value};

/// The contract, as JSON.
fn contract() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contract/openapi.yaml");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("reading {}: {error}", path.display()));
    serde_norway::from_str(&text).expect("contract/openapi.yaml is not readable as YAML")
}

/// A validator for a schema in the contract, named or pointed at.
///
/// A name is `#/components/schemas/<name>`; anything containing a `/` is taken as a JSON
/// pointer, which is how an operation whose response schema is declared inline — `/repos`
/// is the only one — gets validated against the contract rather than against a
/// transcription of it.
pub(crate) fn validator(schema: &str) -> Validator {
    let pointer = if schema.contains('/') {
        schema.to_string()
    } else {
        format!("#/components/schemas/{schema}")
    };

    let mut document = contract();
    assert!(
        document
            .pointer(pointer.trim_start_matches('#'))
            .is_some_and(Value::is_object),
        "contract/openapi.yaml has nothing at {pointer}"
    );

    // A `$ref` at the root, with the rest of the document still there so the reference
    // resolves inside it. Unknown keywords — `openapi`, `info`, `paths` — are ignored by
    // a JSON Schema validator, which is what makes this work.
    document["$ref"] = json!(pointer);

    // `EvidenceRun.document` refers to the evidence-run/v1 schema vendored beside the
    // contract, as `./evidence-run.v1.schema.json`. The contract has no `$id`, so that
    // resolves against the validator's default base, and is registered there.
    let vendored_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contract/evidence-run.v1.schema.json");
    let vendored: Value = serde_json::from_str(
        &std::fs::read_to_string(&vendored_path).expect("the vendored evidence schema"),
    )
    .expect("the vendored evidence schema is JSON");
    let registry = jsonschema::Registry::new()
        .add("json-schema:///evidence-run.v1.schema.json", vendored)
        .expect("registering the evidence schema")
        .prepare()
        .expect("preparing the registry");

    jsonschema::options()
        .with_registry(&registry)
        .build(&document)
        .unwrap_or_else(|error| panic!("building a validator for {pointer}: {error}"))
}

/// Validate, and say what was wrong if it is not valid.
#[track_caller]
fn assert_valid(schema_name: &str, instance: &Value) {
    let validator = validator(schema_name);
    let problems: Vec<String> = validator
        .iter_errors(instance)
        .map(|error| format!("  at {}: {error}", error.instance_path()))
        .collect();

    assert!(
        problems.is_empty(),
        "this body does not validate against {schema_name}:\n{}\nbody was:\n{}",
        problems.join("\n"),
        serde_json::to_string_pretty(instance).unwrap()
    );
}

#[track_caller]
fn assert_invalid(schema_name: &str, instance: &Value, why: &str) {
    let validator = validator(schema_name);
    assert!(
        !validator.is_valid(instance),
        "{schema_name} accepted a body it should have refused ({why}):\n{}",
        serde_json::to_string_pretty(instance).unwrap()
    );
}

// ---------------------------------------------------------------------------
// The validator is doing something
// ---------------------------------------------------------------------------

#[test]
fn the_validator_refuses_a_wrong_body() {
    // A required field left out.
    assert_invalid(
        "Review",
        &json!({ "id": 1, "repo": "acme/portal", "pr": 412, "round": 1,
                 "created_at": "2026-10-09T00:00:00Z" }),
        "head_sha is required",
    );

    // A field the contract does not declare. Every object sets
    // additionalProperties: false, which is what makes a mistyped field name a failure
    // here rather than a field the dashboard silently never sees.
    assert_invalid(
        "Review",
        &json!({ "id": 1, "repo": "acme/portal", "pr": 412, "head_sha": "3f9c2ab",
                 "round": 1, "created_at": "2026-10-09T00:00:00Z", "headSha": "3f9c2ab" }),
        "headSha is not a field of Review",
    );

    // A closed set broken.
    assert_invalid(
        "Error",
        &json!({ "code": "teapot", "message": "I am a teapot." }),
        "teapot is not an ErrorCode",
    );

    // A pattern broken: `key` is `^F[0-9]+$`.
    assert_invalid(
        "Finding",
        &json!({ "review_id": 1, "seq": 1, "key": "finding-1", "lens": "x",
                 "severity": "nit", "claim": "c", "disposition": "in_draft",
                 "created_at": "2026-10-09T00:00:00Z" }),
        "finding-1 does not match ^F[0-9]+$",
    );

    // And the shape that should pass, so a validator that refuses everything is caught
    // as readily as one that accepts everything.
    assert_valid(
        "Error",
        &json!({ "code": "conflict", "message": "The draft is approved." }),
    );
}

// ---------------------------------------------------------------------------
// The three operations that are implemented
// ---------------------------------------------------------------------------

#[test]
fn start_review_validates_as_a_review() {
    let harness = common::start(common::recorded_github());

    let answer = harness.api(
        "POST",
        "/reviews",
        Some(r#"{"pr_url":"https://github.com/devergehq/locus/pull/64"}"#),
    );

    assert_eq!(answer.status, 201, "{}", answer.text());
    assert_valid("Review", &answer.json());
}

#[test]
fn start_review_with_a_supplied_head_validates_as_a_review() {
    let harness = common::start_with_no_github();

    let answer = harness.api(
        "POST",
        "/reviews",
        Some(r#"{"pr_url":"https://github.com/acme/portal/pull/412","head_sha":"3f9c2ab"}"#),
    );

    assert_eq!(answer.status, 201, "{}", answer.text());
    assert_valid("Review", &answer.json());
}

#[test]
fn confirm_brief_validates_as_a_brief() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    let answer = harness.api(
        "POST",
        &format!("/reviews/{}/brief/confirm", seeded.review_id),
        None,
    );

    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("Brief", &answer.json());
}

#[test]
fn every_kind_of_session_reading_validates() {
    // Each of the three shapes the page draws differently: an answer, a session Allele
    // has never heard of, and no Allele to ask.
    let answers = [
        r#"{"result":"status","session":{"session_id":"allele-ae03f8ce","state":"awaiting_input","state_age_secs":372}}"#,
        r#"{"result":"error","code":"bad_request","message":"no session with id allele-ae03f8ce"}"#,
    ];
    for reply in answers {
        let (_dir, socket, _asked) = common::fake_allele(reply);
        let harness = common::start_reading_sessions_from(&socket);
        let seeded = common::seed(&harness.store);
        let answer = harness.api(
            "GET",
            &format!("/reviews/{}/session", seeded.running_review_id),
            None,
        );
        assert_eq!(answer.status, 200, "{}", answer.text());
        assert_valid("ReviewSession", &answer.json());
    }

    // And with a fresh session asked for, which is the record's half.
    let (_dir, socket, _asked) = common::fake_allele(answers[1]);
    let harness = common::start_reading_sessions_from(&socket);
    let seeded = common::seed(&harness.store);
    let answer = harness.api(
        "POST",
        &format!("/reviews/{}/fresh-session", seeded.running_review_id),
        None,
    );
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("ReviewSession", &answer.json());

    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let answer = harness.api(
        "GET",
        &format!("/reviews/{}/session", seeded.running_review_id),
        None,
    );
    assert_valid("ReviewSession", &answer.json());
    assert!(answer.json()["reading"].is_null());
}

#[test]
fn the_problem_statement_validates_and_carries_nothing_of_the_change() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    let answer = harness.api(
        "GET",
        &format!("/reviews/{}/brief/problem-statement", seeded.review_id),
        None,
    );

    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("ProblemStatement", &answer.json());

    // `additionalProperties: false` on the schema is what makes the validation above a
    // statement about what is absent as well as what is present. These are the names the
    // change half would arrive under, asserted by name so a field added to `Brief` and
    // copied into this read by habit fails here.
    let served = answer.json();
    let fields = served.as_object().expect("an object");
    for change_half in [
        "headline",
        "diagram",
        "flow_after",
        "flow_after_caption",
        "support_table",
        "options",
        "blind_pass",
        "blind_pass_state",
        "parts",
        "open_choices",
        "disagreements",
        "approach_verdict",
    ] {
        assert!(
            !fields.contains_key(change_half),
            "{change_half} is the change half and reached the problem statement"
        );
    }
    for problem in served["problems"].as_array().expect("the problems") {
        let problem = problem.as_object().expect("a problem");
        assert!(
            !problem.contains_key("now_fixed"),
            "the \"now\" column leaked"
        );
        assert!(!problem.contains_key("detail_before"), "the detail leaked");
        assert!(!problem.contains_key("detail_after"), "the detail leaked");
    }
}

#[test]
fn a_brief_with_every_row_on_it_validates_whole() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    let answer = harness.api(
        "POST",
        &format!("/reviews/{}/brief/confirm", seeded.review_id),
        None,
    );
    assert_eq!(answer.status, 200, "{}", answer.text());

    let brief = answer.json();
    assert_valid("Brief", &brief);

    // The seed writes every one of the twelve rows, so this is the contract's own
    // statement that the server serves each of them.
    assert!(!brief["flow_before"]
        .as_array()
        .expect("the flow")
        .is_empty());
    assert!(!brief["flow_after"].as_array().expect("the flow").is_empty());
    assert!(!brief["problems"]
        .as_array()
        .expect("the problems")
        .is_empty());
    assert!(brief["support_table"].is_object());
    assert!(brief["blind_pass"].is_object());
    assert_eq!(brief["blind_pass_state"], json!("ran"));
    assert!(!brief["parts"].as_array().expect("the parts").is_empty());
    assert!(!brief["open_choices"]
        .as_array()
        .expect("the choices")
        .is_empty());
    assert!(!brief["disagreements"]
        .as_array()
        .expect("the clashes")
        .is_empty());
    assert!(!brief["options"][0]["verdicts"]
        .as_array()
        .expect("the verdicts")
        .is_empty());
}

#[test]
fn set_finding_disposition_validates_as_a_finding() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    for body in [
        r#"{"disposition":"held_back","reason":"a nit; it goes in the ticket"}"#,
        r#"{"disposition":"suppressed","reason":"no consequence named"}"#,
        r#"{"disposition":"in_draft"}"#,
    ] {
        let answer = harness.api(
            "PATCH",
            &format!("/reviews/{}/findings/1", seeded.review_id),
            Some(body),
        );

        assert_eq!(answer.status, 200, "{}", answer.text());
        assert_valid("Finding", &answer.json());
    }
}

// ---------------------------------------------------------------------------
// The thirteen the store can answer since DEV-860
// ---------------------------------------------------------------------------

#[test]
fn the_inbox_validates() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    let answer = harness.api("GET", "/inbox", None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("Inbox", &answer.json());

    let inbox = answer.json();
    assert!(
        !inbox["briefs_to_confirm"].as_array().unwrap().is_empty(),
        "the seeded record has an unconfirmed brief: {inbox}"
    );
    assert!(
        !inbox["drafts_to_approve"].as_array().unwrap().is_empty(),
        "the seeded record has a draft waiting: {inbox}"
    );
    assert_eq!(
        inbox["in_progress"][0]["layers_total"], 7,
        "the screen's \"Layer 5 of 7\" needs the total stated"
    );
    assert!(
        inbox["in_progress"][0]["session_alive"].is_null(),
        "Allele owns session liveness and nothing tells this server about it; null is \
         the honest answer and the screen has to render it"
    );

    // **`totals.items` is the five waiting groups and nothing else**, which nothing
    // asserted until DEV-930 — and by then three files computed it three ways: the server
    // left out the developer's own pull requests, sample mode put them in, and the store's
    // example test added the reviews in progress as well. The sum is written down here so
    // a fourth answer fails rather than ships.
    let group = |name: &str| inbox[name].as_array().expect(name).len();
    assert_eq!(
        inbox["totals"]["items"]
            .as_u64()
            .map(|items| items as usize),
        Some(
            group("briefs_to_confirm")
                + group("drafts_to_approve")
                + group("author_replies")
                + group("own_prs_without_reviewer")
                + group("proposed_rules")
        ),
        "totals.items is the five waiting groups' combined length: {inbox}"
    );
    // **`in_progress` is not empty**, or the sum above would hold whether it counted or
    // not. Nothing in it asks the developer for anything, and the screen's headline counts
    // what does.
    //
    // The posted group *is* empty here — the seeded record has nothing posted — so its
    // term in that sum was vacuous. Posting one below is what makes it carry weight.
    assert!(
        group("in_progress") > 0,
        "the seeded record has a session running: {inbox}"
    );
    // **And `awaiting_session` is outside that sum too, which DEV-994 added.** It is the
    // clearest of the three: it reports that the work has *not* been picked up, and the one
    // thing the developer cannot do about that is pick it up, because Review Desk does not
    // dispatch. The sum above names the five it counts, so a group added to it would fail
    // this assertion rather than quietly inflate the screen's headline.
    //
    // The seeded record happens to hold none — every review in it is in some other group —
    // so this says only that the array is there and is an array. What the group *holds* is
    // asserted in `requested.rs`, which seeds the shapes.
    assert!(
        inbox["awaiting_session"].is_array(),
        "the group is served whether or not it is empty: {inbox}"
    );

    harness
        .store
        .approve_draft(
            seeded.review_id,
            review_desk_store::ReviewEvent::RequestChanges,
            review_desk_store::Actor::Developer,
            &common::shown(&harness.store, seeded.review_id),
        )
        .expect("signed off");
    harness
        .store
        .post_draft(seeded.review_id, "gh-review-3401")
        .expect("posted");

    let after = harness.api("GET", "/inbox", None).json();
    assert_valid("Inbox", &after);
    let group = |name: &str| after[name].as_array().expect(name).len();
    assert!(
        group("posted_awaiting_author") > 0,
        "a posted review with an open pull request: {after}"
    );
    assert_eq!(
        after["totals"]["items"]
            .as_u64()
            .map(|items| items as usize),
        Some(
            group("briefs_to_confirm")
                + group("drafts_to_approve")
                + group("author_replies")
                + group("own_prs_without_reviewer")
                + group("proposed_rules")
        ),
        "the sum still names the five waiting groups once a review has been posted. \
         Posting changes what is in them — an approved draft leaves `drafts_to_approve` — \
         and what it must not change is which groups are counted: {after}"
    );
}

#[test]
fn a_posted_review_whose_pull_request_is_open_is_served_as_waiting_on_its_author() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    // Before anything is posted the group is empty, and an empty array is a claim: it
    // says the record holds no posted review with an open pull request.
    let before = harness.api("GET", "/inbox", None).json();
    assert_valid("Inbox", &before);
    assert_eq!(
        before["posted_awaiting_author"].as_array().map(Vec::len),
        Some(0)
    );

    harness
        .store
        .approve_draft(
            seeded.review_id,
            review_desk_store::ReviewEvent::RequestChanges,
            review_desk_store::Actor::Developer,
            &common::shown(&harness.store, seeded.review_id),
        )
        .expect("signed off");
    harness
        .store
        .post_draft(seeded.review_id, "gh-review-3312")
        .expect("posted");

    let answer = harness.api("GET", "/inbox", None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    let inbox = answer.json();
    assert_valid("Inbox", &inbox);

    let posted = &inbox["posted_awaiting_author"];
    assert_eq!(
        posted.as_array().map(Vec::len),
        Some(1),
        "an empty group would validate and check nothing: {inbox}"
    );
    let item = &posted[0];
    assert_eq!(item["review_id"], seeded.review_id);
    assert_eq!(item["posted_as"], "request_changes");
    assert!(item["posted_at"].is_string());
    assert_eq!(
        item["rounds_on_pr"], item["round"],
        "the group holds only the newest round, so these are the same number"
    );

    // **Nothing has harvested it, so the three figures are absent and not nought.**
    // Zero replies on a review nobody has read back is the absence of a measurement.
    assert!(item["harvested_at"].is_null());
    assert!(item["pr_state"].is_null(), "nothing has looked");
    for field in ["replies", "threads_resolved", "code_changed_after"] {
        assert!(
            item[field].is_null(),
            "{field} is served as null until something has looked: {item}"
        );
    }

    // And a merged pull request leaves the group: there is no author left to wait for.
    harness
        .store
        .set_review_pr_state(
            seeded.review_id,
            review_desk_store::PrState::Merged,
            Some(review_desk_store::now()),
        )
        .expect("merged");
    let after = harness.api("GET", "/inbox", None).json();
    assert_valid("Inbox", &after);
    assert_eq!(
        after["posted_awaiting_author"].as_array().map(Vec::len),
        Some(0),
        "merged at its last harvest: {after}"
    );
}

#[test]
fn every_pull_request_state_the_store_has_validates_on_the_wire() {
    // **Every value, not the one the happy path writes.** A contract enum missing a Rust
    // variant is caught here and nowhere else, which is the idiom the provenance tests
    // already use for `SourceKind` and `FileCheck`.
    for state in review_desk_store::PrState::ALL {
        let harness = common::start_with_no_github();
        let seeded = common::seed(&harness.store);
        harness
            .store
            .set_review_pr_state(seeded.review_id, *state, Some(review_desk_store::now()))
            .expect("the state");

        let answer = harness.api("GET", &format!("/reviews/{}", seeded.review_id), None);
        assert_eq!(answer.status, 200, "{}", answer.text());
        assert_valid("ReviewDetail", &answer.json());
        assert_eq!(
            answer.json()["review"]["pr_state"],
            state.as_str(),
            "the wire word for {state:?}"
        );
    }
}

#[test]
fn the_reviews_list_validates() {
    let harness = common::start_with_no_github();

    // Empty first: a list with nothing in it still has to be the shape it says, and that
    // is the shape a first run serves.
    let empty = harness.api("GET", "/reviews", None);
    assert_eq!(empty.status, 200, "{}", empty.text());
    assert_valid(REVIEWS_SCHEMA, &empty.json());
    assert!(
        empty.json()["repo"].is_null(),
        "no repository was asked for"
    );

    let seeded = common::seed(&harness.store);
    let answer = harness.api("GET", "/reviews", None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    let listed = answer.json();
    assert_valid(REVIEWS_SCHEMA, &listed);

    let rows = listed["reviews"].as_array().expect("the rows");
    assert!(
        !rows.is_empty(),
        "an empty list would validate and check nothing: {listed}"
    );
    let row = rows
        .iter()
        .find(|row| row["review"]["id"] == seeded.review_id)
        .expect("the seeded review is listed");
    assert_eq!(row["steps_total"], 7, "stated, so no screen carries a 7");
    assert!(
        row["step_state"].is_string(),
        "the state comes with the number: a bare step name reads as the step the review \
         is waiting at, and for a finished step that is the step it has left — {row}"
    );

    // The repository filter, and the refusal that stops a typo reading as an empty
    // record: "nothing here" and "no such repository" are different answers.
    let filtered = harness.api("GET", "/reviews?repo=acme/portal", None);
    assert_eq!(filtered.status, 200, "{}", filtered.text());
    assert_valid(REVIEWS_SCHEMA, &filtered.json());
    assert_eq!(filtered.json()["repo"], "acme/portal");

    let refused = harness.api("GET", "/reviews?repo=notarepo", None);
    assert_eq!(refused.status, 400);
    assert_eq!(refused.error_code(), "invalid_value");
    assert_valid("Error", &refused.json());
}

/// The inline 200 schema of `listReviews`, by pointer: like `listReviewTimings`, it has no
/// named component because only this operation serves that shape.
const REVIEWS_SCHEMA: &str = "#/paths/~1reviews/get/responses/200/content/application~1json/schema";

#[test]
fn the_contract_says_step_seven_is_never_with_the_agent() {
    // **DEV-933 made this a rule the contract has to hold.** A harvest sets step 7
    // `running` while the pull request is open, which is a quarter-hourly read of GitHub
    // and not a session working — so "in progress" leaves it out, and a contract that
    // still allowed 7 here would let the server regress with nothing to catch it.
    //
    // **Every required field is on both bodies below, including the one asserted invalid.**
    // DEV-936 made the ticket pair required, DEV-957 added `round` and DEV-983 added
    // `newest_round`, and a body missing any of them is invalid for *that* reason — so
    // without them the refusal below would pass while saying nothing about step 7, which is
    // the only thing it exists to say.
    let newest_round = json!({
        "review_id": 1,
        "round": 1,
        "title": "Retry failed webhook deliveries",
        "ticket_id": "ABC-231",
        "ticket_url": "https://linear.app/acme/issue/ABC-231",
    });
    let at_the_harvest = json!({
        "review_id": 1,
        "pull_request": { "repo": "acme/portal", "pr": 412 },
        "ticket_id": "ABC-231",
        "ticket_url": "https://linear.app/acme/issue/ABC-231",
        "round": 1,
        "newest_round": newest_round,
        "layer_number": 7,
        "layer_name": "harvest",
        "layers_total": 7,
    });
    assert_invalid(
        "InboxInProgressItem",
        &at_the_harvest,
        "step 7 is the harvest, and a harvest is not a session at work",
    );

    // Every other step still passes, which is what makes the refusal above mean
    // something rather than being a schema nobody can satisfy.
    assert_valid(
        "InboxInProgressItem",
        &json!({
            "review_id": 1,
            "pull_request": { "repo": "acme/portal", "pr": 412 },
            "ticket_id": "ABC-231",
            "ticket_url": "https://linear.app/acme/issue/ABC-231",
            "round": 1,
            "newest_round": newest_round,
            "layer_number": 5,
            "layer_name": "code_review",
            "layers_total": 7,
        }),
    );
}

#[test]
fn a_harvested_review_is_not_served_as_in_progress() {
    // The same rule from the other end: the live response, with a review whose only
    // running step is the harvest. Without the exclusion in `reviews_in_progress` this
    // body fails the schema above — which is the point of writing both.
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    let store = &harness.store;
    store
        .set_review_links(
            seeded.review_id,
            review_desk_store::ReviewLinks {
                github_review_id: Some("PRR_kwDOA1".to_string()),
                ..Default::default()
            },
        )
        .expect("the session reports the review posted");
    store
        .record_harvest_step(seeded.review_id)
        .expect("a harvest reads it")
        .expect("a posted review has a harvest step");

    let answer = harness.api("GET", "/inbox", None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("Inbox", &answer.json());

    let numbers: Vec<i64> = answer.json()["in_progress"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|item| item["layer_number"].as_i64().expect("a layer number"))
        .collect();
    assert!(
        !numbers.contains(&7),
        "a harvest reading GitHub is not a session at work: {numbers:?}"
    );
}

#[test]
fn an_empty_inbox_still_validates() {
    // Nothing seeded. Every group is an empty array and every figure is a real zero or a
    // null — the shape a first run serves, which is the one nobody tests and everybody
    // sees first.
    let harness = common::start_with_no_github();

    let answer = harness.api("GET", "/inbox", None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("Inbox", &answer.json());
    assert_eq!(answer.json()["totals"]["items"], 0);
}

#[test]
fn the_repository_list_validates() {
    let harness = common::start_with_no_github();
    common::seed(&harness.store);

    let answer = harness.api("GET", "/repos", None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid(
        "#/paths/~1repos/get/responses/200/content/application~1json/schema",
        &answer.json(),
    );

    let repos = answer.json();
    let names: Vec<String> = repos["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|repo| repo["repo"].as_str().unwrap().to_string())
        .collect();
    assert!(
        names.contains(&"acme/portal".to_string())
            && names.contains(&"acme/billing-api".to_string()),
        "both seeded repositories should be listed; got {names:?}"
    );
}

#[test]
fn one_review_validates_whole() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    let answer = harness.api("GET", &format!("/reviews/{}", seeded.review_id), None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("ReviewDetail", &answer.json());

    let detail = answer.json();
    assert_eq!(
        detail["layers"].as_array().unwrap().len(),
        7,
        "the contract requires exactly seven layers, written or not"
    );
    assert_eq!(
        detail["brief"]["options"].as_array().unwrap().len(),
        2,
        "the structured options come from the brief_option table: {detail}"
    );
    assert_eq!(detail["draft_status"], "ready");
    assert_eq!(detail["finding_dispositions"]["in_draft"], 1);
    assert_eq!(detail["finding_dispositions"]["held_back"], 1);
}

#[test]
fn a_review_with_nothing_on_it_still_validates() {
    // No brief, no findings, no draft, no layers written. Every optional thing is null
    // or empty and the seven layers are all `pending`.
    let harness = common::start_with_no_github();
    let bare = harness
        .store
        .open_review("acme/bare", 1, "abc1234")
        .unwrap()
        .review
        .id;

    let answer = harness.api("GET", &format!("/reviews/{bare}"), None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("ReviewDetail", &answer.json());
    assert!(answer.json()["brief"].is_null());
    assert!(answer.json()["draft_status"].is_null());
    assert_eq!(answer.json()["layers"].as_array().unwrap().len(), 7);
    assert_eq!(answer.json()["coverage"]["source"], "none");
    assert!(answer.json()["description_lint"].is_null());
}

#[test]
fn a_review_that_recorded_where_its_understanding_came_from_validates_whole() {
    // The other half of `a_review_with_nothing_on_it_still_validates`: every one of the
    // four lists DEV-875 adds is present and non-empty, each closed set has a value on the
    // wire, and the coverage record is the change map rather than the sentence.
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    harness
        .store
        .put_review_sources(
            seeded.review_id,
            review_desk_store::SourceKind::ALL
                .iter()
                .map(|kind| review_desk_store::NewReviewSource {
                    kind: *kind,
                    label: format!("read from the {kind}"),
                    link: Some("https://example.invalid/x".to_string()),
                    status: None,
                    note: None,
                })
                .collect(),
        )
        .expect("the sources");

    harness
        .store
        .put_description_lint(
            seeded.review_id,
            review_desk_store::DescriptionLintStatus::ALL
                .iter()
                .map(|status| review_desk_store::NewDescriptionLintResult {
                    label: format!("the {status} check"),
                    status: *status,
                    detail: Some("what it found".to_string()),
                })
                .collect(),
        )
        .expect("the description lint");

    harness
        .store
        .put_acceptance_criteria(
            seeded.review_id,
            vec![
                review_desk_store::NewAcceptanceCriterion {
                    text: "met, pointing at a place".to_string(),
                    status: review_desk_store::CriterionStatus::Met,
                    finding_seq: None,
                    file: Some("jobs/DeliverWebhook.php".to_string()),
                    line: Some(61),
                    note: None,
                },
                review_desk_store::NewAcceptanceCriterion {
                    text: "not met, pointing at a finding".to_string(),
                    status: review_desk_store::CriterionStatus::NotMet,
                    finding_seq: Some(1),
                    file: None,
                    line: None,
                    note: None,
                },
                review_desk_store::NewAcceptanceCriterion {
                    text: "not in this pull request, with a note".to_string(),
                    status: review_desk_store::CriterionStatus::NotInThisPr,
                    finding_seq: None,
                    file: None,
                    line: None,
                    note: Some("it follows in ABC-240".to_string()),
                },
            ],
        )
        .expect("the criteria");

    harness
        .store
        .put_file_changes(
            seeded.review_id,
            review_desk_store::FileCheck::ALL
                .iter()
                .enumerate()
                .map(|(index, checked)| review_desk_store::NewFileChange {
                    path: format!("src/file{index}.rs"),
                    summary: format!("looked at it: {checked}"),
                    lines_added: index as i64,
                    lines_removed: 0,
                    checked: *checked,
                    // Required for `not_reviewed` and harmless for the rest.
                    how_checked: Some(format!("{checked}, and here is why")),
                })
                .collect(),
        )
        .expect("the change map");

    let answer = harness.api("GET", &format!("/reviews/{}", seeded.review_id), None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("ReviewDetail", &answer.json());

    let detail = answer.json();
    assert_eq!(detail["sources"].as_array().unwrap().len(), 3);
    assert_eq!(detail["criteria"].as_array().unwrap().len(), 3);
    assert_eq!(
        detail["description_lint"]["passes"], false,
        "one of the three results is a failure"
    );
    assert_eq!(detail["coverage"]["source"], "files");
    assert_eq!(detail["coverage"]["files"].as_array().unwrap().len(), 4);
    assert!(
        detail["not_checked"].is_null(),
        "the change map is the coverage record, so the sentence is not served as one"
    );
}

#[test]
fn the_draft_validates() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    let answer = harness.api("GET", &format!("/reviews/{}/draft", seeded.review_id), None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("DraftDetail", &answer.json());

    let detail = answer.json();
    assert_eq!(detail["lint"]["passes"], true);
    assert_eq!(
        detail["held_back"].as_array().unwrap().len(),
        1,
        "the seeded record holds one nit back"
    );
    assert_eq!(
        detail["edits"].as_array().unwrap().len(),
        1,
        "a developer's cut is an edit the screen lists: {detail}"
    );
}

#[test]
fn a_draft_whose_lint_has_not_run_serves_a_null_lint() {
    let harness = common::start_with_no_github();
    let review_id = harness
        .store
        .open_review("acme/portal", 9, "abc1234")
        .unwrap()
        .review
        .id;
    harness
        .store
        .put_draft(
            review_id,
            review_desk_store::NewDraft {
                body: String::new(),
                status: review_desk_store::DraftStatus::Drafting,
                lint: None,
                sections: None,
            },
        )
        .unwrap();

    let answer = harness.api("GET", &format!("/reviews/{review_id}/draft"), None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("DraftDetail", &answer.json());
    assert!(
        answer.json()["lint"].is_null(),
        "a lint that has not run is null, not passes: false — the contract was changed \
         in this pull request to allow it"
    );
}

#[test]
fn the_conversation_validates_whole() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let path = format!("/reviews/{}/messages", seeded.review_id);

    let asked = harness.api("POST", &path, Some(r#"{"step":"draft","body":"Why?"}"#));
    assert_eq!(asked.status, 201, "{}", asked.text());
    assert_valid("ReviewMessage", &asked.json());

    harness
        .store
        .reply_from_session(
            seeded.review_id,
            review_desk_store::ReviewLayerName::Draft,
            "Because.",
            Some(1),
        )
        .expect("the session replies");

    // DEV-1332: an ask about a finding, and an answer in the contract's shape to it.
    let about = harness.api(
        "POST",
        &path,
        Some(r#"{"step":"code_review","body":"Web too?","about":{"tab":"findings","finding":9}}"#),
    );
    assert_eq!(about.status, 201, "{}", about.text());
    assert_valid("ReviewMessage", &about.json());
    assert_eq!(about.json()["about"]["finding"], 9);
    harness
        .store
        .answer_from_session(
            seeded.review_id,
            review_desk_store::ReviewLayerName::CodeReview,
            r#"{"kind":"answer","headline":"Yes.","cites":["F9"],
                "suggests":[{"type":"set_aside","finding":"F9","why":"Fixed in 3a1b."}]}"#,
            Some(about.json()["seq"].as_i64().unwrap()),
        )
        .expect("the session answers in the contract's shape");

    let list = harness.api("GET", &path, None);
    assert_eq!(list.status, 200);
    assert_valid("MessageList", &list.json());
    let messages = list.json()["messages"].as_array().unwrap().clone();
    let last = messages.last().unwrap();
    assert_eq!(last["parsed"], true);
    assert_eq!(last["answer"]["suggests"][0]["type"], "set_aside");
    assert!(
        last["body"].as_str().unwrap().contains("set_aside"),
        "the raw body too"
    );
    assert_eq!(
        messages[1]["parsed"], false,
        "the prose reply is not parsed"
    );
}

#[test]
fn an_ask_about_a_finding_off_its_tab_is_refused() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let path = format!("/reviews/{}/messages", seeded.review_id);
    let refused = harness.api(
        "POST",
        &path,
        Some(r#"{"step":"draft","body":"Hm?","about":{"tab":"overview","finding":9}}"#),
    );
    assert_eq!(refused.status, 400, "{}", refused.text());
    assert_eq!(refused.json()["code"], "invalid_value");
    assert!(harness.store.messages(seeded.review_id).unwrap().is_empty());
}

#[test]
fn saving_approving_and_sending_back_a_draft_all_validate() {
    for (method, suffix, body) in [
        ("PUT", "", r#"{"body":"An edited review body.","edits":[]}"#),
        ("POST", "/approve", r#"{"event":"request_changes"}"#),
        ("POST", "/send-back", r#"{"note":"cut the nits"}"#),
    ] {
        let harness = common::start_with_no_github();
        let seeded = common::seed(&harness.store);
        let path = format!("/reviews/{}/draft{suffix}", seeded.review_id);

        let answer = harness.api(method, &path, Some(body));
        assert_eq!(answer.status, 200, "{method} {path}: {}", answer.text());
        assert_valid("DraftDetail", &answer.json());
    }
}

#[test]
fn the_nit_ticket_validates() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let path = format!("/reviews/{}/held-back/ticket", seeded.review_id);

    let asked = harness.api("POST", &path, Some("{}"));
    assert_eq!(asked.status, 200, "{}", asked.text());
    assert_valid("NitTicket", &asked.json());
    assert_eq!(asked.json()["status"], "requested");

    let filed = harness.api("POST", &path, Some(r#"{"ticket_id":"ABC-999"}"#));
    assert_eq!(filed.status, 200, "{}", filed.text());
    assert_valid("NitTicket", &filed.json());
    assert_eq!(filed.json()["status"], "filed");
    assert_eq!(filed.json()["ticket_id"], "ABC-999");
}

#[test]
fn the_finished_review_timings_validate() {
    // **The one new operation whose served response nothing validated.**
    // `tests/timings.rs` asserts its values and `store/tests/contract_examples.rs` checks
    // what the *store* can build; neither puts what the server actually writes past the
    // schema, which is this file's whole job — an agreement nothing checks is a document.
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    // Empty first: an operation whose list is empty still has to be the shape it says.
    let empty = harness.api("GET", "/timings", None);
    assert_eq!(empty.status, 200, "{}", empty.text());
    assert_valid(TIMINGS_SCHEMA, &empty.json());

    harness
        .store
        .approve_draft(
            seeded.review_id,
            review_desk_store::ReviewEvent::Comment,
            review_desk_store::Actor::Developer,
            &common::shown(&harness.store, seeded.review_id),
        )
        .expect("signed off");
    harness
        .store
        .post_draft(seeded.review_id, "gh-review-3312")
        .expect("posted");

    let answer = harness.api("GET", "/timings", None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    let listed = answer.json();
    assert_valid(TIMINGS_SCHEMA, &listed);
    assert_eq!(
        listed["reviews"].as_array().map(Vec::len),
        Some(1),
        "an empty list would validate and check nothing: {listed}"
    );
}

/// The inline 200 schema of `listReviewTimings`, by pointer: it has no named component,
/// being the one shape only this operation serves.
const TIMINGS_SCHEMA: &str = "#/paths/~1timings/get/responses/200/content/application~1json/schema";

#[test]
fn the_rules_page_validates() {
    let harness = common::start_with_no_github();
    common::seed(&harness.store);

    for path in ["/rules", "/rules?repo=acme/portal"] {
        let answer = harness.api("GET", path, None);
        assert_eq!(answer.status, 200, "{path}: {}", answer.text());
        assert_valid("RulesPage", &answer.json());
    }

    let all = harness.api("GET", "/rules", None).json();
    assert_eq!(
        all["proposed"].as_array().unwrap().len(),
        1,
        "the screen's whole purpose is deciding on proposals, so they are included: {all}"
    );
    assert_eq!(all["active"].as_array().unwrap().len(), 1);
    assert!(all["repo"].is_null(), "no repo means every repository");
    assert_eq!(all["summary"]["active_rules_cap"], 20);
}

#[test]
fn every_rule_operation_validates() {
    for (suffix, body) in [
        ("promote", r#"{"to_stage":"lint"}"#),
        ("dismiss", r#"{"reason":"no consequence named"}"#),
        ("retire", r#"{"reason":"nothing has cited it"}"#),
        ("defer", r#"{"days":60}"#),
    ] {
        let harness = common::start_with_no_github();
        let seeded = common::seed(&harness.store);
        let path = format!("/rules/{}/{suffix}", seeded.rule_id);

        let answer = harness.api("POST", &path, Some(body));
        assert_eq!(answer.status, 200, "{path}: {}", answer.text());
        assert_valid("Rule", &answer.json());
    }
}

// ---------------------------------------------------------------------------
// Every failure, including the thirteen that wait on the store
// ---------------------------------------------------------------------------

#[test]
fn every_refusal_validates_as_an_error() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let review = seeded.review_id;

    let refusals: Vec<(&str, String, Option<&str>)> = vec![
        // 400, a malformed link
        (
            "POST",
            "/reviews".to_string(),
            Some(r#"{"pr_url":"nonsense"}"#),
        ),
        // 400, a body that is not the right shape
        ("POST", "/reviews".to_string(), Some(r#"{"nope":1}"#)),
        // 400, no body at all
        ("POST", "/reviews".to_string(), None),
        // 400, a closed set broken
        (
            "PATCH",
            format!("/reviews/{review}/findings/1"),
            Some(r#"{"disposition":"wontfix"}"#),
        ),
        // 400, a reason that is required and absent
        (
            "PATCH",
            format!("/reviews/{review}/findings/1"),
            Some(r#"{"disposition":"held_back"}"#),
        ),
        // 404, no such review
        ("POST", "/reviews/9001/brief/confirm".to_string(), None),
        // 404, no such endpoint
        ("GET", "/nonsense".to_string(), None),
        // 502, GitHub could not be read
        (
            "POST",
            "/reviews".to_string(),
            Some(r#"{"pr_url":"https://github.com/acme/portal/pull/77"}"#),
        ),
        // 409, a draft that holds back no nits has no ticket to ask for
        (
            "POST",
            format!("/reviews/{}/held-back/ticket", seeded.other_review_id),
            Some("{}"),
        ),
        // 400, a stage that does not follow the rule's current one
        (
            "POST",
            format!("/rules/{}/promote", seeded.rule_id),
            Some(r#"{"to_stage":"proposed"}"#),
        ),
        // 400, a period outside what the contract allows
        (
            "POST",
            format!("/rules/{}/defer", seeded.rule_id),
            Some(r#"{"days":4000}"#),
        ),
        // 400, a repository that is not one
        ("GET", "/rules?repo=notarepo".to_string(), None),
    ];

    for (method, path, body) in refusals {
        let answer = harness.api(method, &path, body);
        assert!(
            answer.status >= 400,
            "{method} {path} with body {body:?} was expected to be refused; \
             it answered {} with {}",
            answer.status,
            answer.text()
        );
        assert_valid("Error", &answer.json());
    }
}

// ---------------------------------------------------------------------------
// The one conversion the contract asks the server to make
// ---------------------------------------------------------------------------

#[test]
fn every_time_on_the_wire_is_rfc_3339_in_utc() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    let created = harness
        .api(
            "POST",
            "/reviews",
            Some(r#"{"pr_url":"https://github.com/acme/portal/pull/500","head_sha":"3f9c2ab"}"#),
        )
        .json();
    let confirmed = harness
        .api(
            "POST",
            &format!("/reviews/{}/brief/confirm", seeded.review_id),
            None,
        )
        .json();

    let mut times = Vec::new();
    for body in [&created, &confirmed] {
        collect_times(body, &mut times);
    }

    assert!(!times.is_empty(), "no times were served to check");
    for time in times {
        assert!(
            looks_like_rfc_3339_utc(&time),
            "{time:?} is not RFC 3339 in UTC; the store holds epoch seconds and the \
             server converts at this boundary"
        );
    }
}

/// Every string value under a key the contract declares as a time.
fn collect_times(body: &Value, found: &mut Vec<String>) {
    let Some(object) = body.as_object() else {
        return;
    };
    for (key, value) in object {
        let is_a_time = key.ends_with("_at") || key == "checked_at";
        match value {
            Value::String(text) if is_a_time => found.push(text.clone()),
            Value::Object(_) => collect_times(value, found),
            Value::Array(items) => items.iter().for_each(|item| collect_times(item, found)),
            _ => {}
        }
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ`, which is what the contract's `Z` offset means.
fn looks_like_rfc_3339_utc(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 20
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit)
        && bytes[10] == b'T'
        && bytes[11..13].iter().all(u8::is_ascii_digit)
        && bytes[13] == b':'
        && bytes[14..16].iter().all(u8::is_ascii_digit)
        && bytes[16] == b':'
        && bytes[17..19].iter().all(u8::is_ascii_digit)
        && bytes[19] == b'Z'
}

// -- a second round of the same pull request (DEV-873) -------------------------------

#[test]
fn a_second_round_validates_whole_and_carries_the_timeline() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let store = &harness.store;

    // The seeded review is round 1 of acme/portal#412 with two findings. Post it, let
    // something come back, and open round 2 on a new head commit.
    store
        .approve_draft(
            seeded.review_id,
            review_desk_store::ReviewEvent::RequestChanges,
            review_desk_store::Actor::Developer,
            &common::shown(store, seeded.review_id),
        )
        .expect("the developer approves round 1");
    store
        .post_draft(seeded.review_id, "gh-review-1")
        .expect("the session reports it posted");
    store
        .add_outcome(
            review_desk_store::FindingRef {
                review_id: seeded.review_id,
                seq: 1,
            },
            review_desk_store::NewOutcome {
                kind: review_desk_store::OutcomeKind::Replied,
                actor: review_desk_store::Actor::Author,
                detail: Some("I would rather do it in ABC-240.".to_string()),
                occurred_at: None,
            },
        )
        .expect("the author replied");

    let second = store
        .open_review("acme/portal", 412, "9d02e71")
        .expect("round 2")
        .review
        .id;

    store
        .put_round_commits(
            second,
            &[review_desk_store::NewRoundCommit {
                sha: "a41c9e2".to_string(),
                summary: "Send an idempotency key with each delivery".to_string(),
                committed_at: Some(1_791_584_040),
                files: vec!["jobs/DeliverWebhook.php".to_string()],
            }],
        )
        .expect("what changed since round 1");

    store
        .carry_finding(
            seeded.review_id,
            second,
            1,
            &review_desk_store::FindingCarry {
                status: review_desk_store::RoundStatus::Fixed,
                by: review_desk_store::DecidedBy::Agent,
                checked: Some("Their new test fails with the fix reverted.".to_string()),
                commit: Some("a41c9e2".to_string()),
            },
        )
        .expect("carry F1 as fixed");

    let answer = harness.api("GET", &format!("/reviews/{second}"), None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("ReviewDetail", &answer.json());

    let detail = answer.json();

    // The timeline.
    let rounds = detail["rounds"].as_array().expect("the rounds");
    assert_eq!(rounds.len(), 2, "oldest first: {detail}");
    assert_eq!(rounds[0]["round"], 1);
    assert_eq!(rounds[0]["event"], "request_changes");
    assert!(
        rounds[0]["posted_at"].is_string(),
        "round 1 was posted, and the time is RFC 3339 at this boundary: {detail}"
    );
    assert_eq!(rounds[0]["replies"], 1, "and one reply came back");
    assert_eq!(rounds[1]["round"], 2);
    assert_eq!(rounds[1]["posted_at"], Value::Null);
    assert_eq!(rounds[1]["commits"], 1);
    assert_eq!(rounds[1]["statuses"]["fixed"], 1);

    // What changed since the previous round.
    let commits = detail["commits_since_previous_round"]
        .as_array()
        .expect("the commits");
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0]["sha"], "a41c9e2");
    assert_eq!(commits[0]["position"], 0);
    assert_eq!(commits[0]["files"][0], "jobs/DeliverWebhook.php");

    // And the finding's place in this round.
    let carried = &detail["findings"][0];
    assert_eq!(carried["seq"], 1, "F1 in round 1 is F1 in round 2");
    assert_eq!(carried["key"], "F1");
    assert_eq!(carried["round_status"], "fixed");
    assert_eq!(carried["round_status_by"], "agent");
    assert_eq!(carried["round_status_commit"], "a41c9e2");
    assert_eq!(carried["continues_review_id"], seeded.review_id);
    assert_eq!(carried["continues_round"], 1, "\"raised in round 1\"");
    assert_eq!(carried["rounds_open"], 0, "it is fixed, so it is not open");
    assert_eq!(
        carried["late"],
        Value::Null,
        "a carried finding is not late; it is open or it is answered"
    );

    // **And the commit its line was measured on is round one's, not this round's head.**
    // DEV-978: the carry copies the number, so it copies the commit that number is an
    // address against. Round 2 is at 9d02e71 and line 58 there is a different line.
    assert_eq!(
        carried["line"], 58,
        "the line is round one's, as the carry has always copied it"
    );
    assert_eq!(
        carried["line_sha"], "3f9c2ab",
        "and so is its commit. Pairing this round's 9d02e71 with round one's line 58 is          the defect DEV-978 is: {carried:#}"
    );
    assert_eq!(
        detail["review"]["head_sha"], "9d02e71",
        "which is a different commit from the one the review is of"
    );
}

#[test]
fn a_first_round_serves_a_timeline_of_one_and_no_commits() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);

    let detail = harness
        .api("GET", &format!("/reviews/{}", seeded.review_id), None)
        .json();

    assert_eq!(
        detail["rounds"].as_array().unwrap().len(),
        1,
        "a review is itself a round, so the timeline is never empty: {detail}"
    );
    assert_eq!(detail["rounds"][0]["round"], 1);
    assert_eq!(
        detail["commits_since_previous_round"],
        json!([]),
        "a first round has nothing before it to have changed"
    );
    assert_eq!(detail["findings"][0]["round_status"], "new");
    assert_eq!(detail["findings"][0]["continues_review_id"], Value::Null);
    assert_eq!(detail["findings"][0]["late"], Value::Null);
}

/// **`RepoName`'s pattern and `normalise::is_repo_name` are held to each other.**
///
/// They were not, and the gap has a precise shape — which is worth stating precisely,
/// because the first version of this comment got it wrong in the direction that flatters
/// the test. **An inverted pattern would not have survived**: `RepoName` is `$ref`'d by
/// `Review.repo`, `InboxPr.repo`, `RepoSummary.repo` and `RuleScope.repo`, so every example
/// carrying `acme/portal` is already a positive test of it, and `validate-examples.mjs`
/// fails across a dozen files. Measured, by inverting it.
///
/// **What the suite could not catch is a pattern that is too loose** — one that drops the
/// `.`/`..` guard, which is exactly the state before DEV-936 wrote the guard in. Nothing
/// anywhere carried a bad repository name, so the guard was unexercised in the only
/// direction it exists for. Measured that way too: revert the pattern to the bare class and
/// this test fails while everything else stays green.
///
/// **One list, two validators.** The contract's pattern is read out of `openapi.yaml` and the
/// store's rule is the function the command line goes through, so a change to either without
/// the other fails here. That matters because the two are enforced in different places: a
/// request is refused by the server, and `review open` never goes near it.
#[test]
fn the_contracts_repository_pattern_is_the_rule_the_store_enforces() {
    // Three dots is a legal repository name; only `.` and `..` exactly are not. Keeping it
    // in the accepted list is what stops either side being "tightened" into refusing it.
    let accepted = [
        "acme/portal",
        "devergehq/review-desk.v2_beta-1",
        "a/b",
        ".../x",
        "x/...",
        "..a/b",
        "a/b..",
        ".a/.b",
        "-/_",
    ];
    let refused = [
        "../..",
        "./portal",
        "acme/..",
        "acme/.",
        "../portal",
        "acme/portal#x",
        "acme/portal?x=1",
        "acme/port al",
        "acme/portal/extra",
        "acme/",
        "/portal",
        "acme",
        "",
    ];

    for repo in accepted {
        assert_valid("RepoName", &json!(repo));
        assert!(
            review_desk_store::is_repo_name(repo),
            "the store refuses {repo:?}, which the contract accepts"
        );
    }

    for repo in refused {
        assert_invalid(
            "RepoName",
            &json!(repo),
            "a repository name is in the class, and neither half is `.` or `..`",
        );
        assert!(
            !review_desk_store::is_repo_name(repo),
            "the store accepts {repo:?}, which the contract refuses"
        );
    }
}

// ---------------------------------------------------------------------------
// Evidence runs (DEV-1550)
// ---------------------------------------------------------------------------

/// The review's evidence, served on `getReview`.
fn evidence_of(harness: &common::Harness, review_id: i64) -> Value {
    let answer = harness.api("GET", &format!("/reviews/{review_id}"), None);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_valid("ReviewDetail", &answer.json());
    answer.json()["evidence"].clone()
}

#[test]
fn a_review_with_no_evidence_run_serves_null() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    assert_eq!(evidence_of(&harness, seeded.review_id), Value::Null);
}

#[test]
fn a_run_on_the_head_is_served_fresh_with_its_counts() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let _dir = common::put_evidence(&harness.store, seeded.review_id, "3f9c2ab");

    let evidence = evidence_of(&harness, seeded.review_id);
    assert_eq!(evidence["run"], 2);
    assert_eq!(evidence["stale"], false);
    assert_eq!(evidence["stale_rows"], json!([]));
    assert_eq!(evidence["criteria_met"], 4);
    assert_eq!(evidence["evidence_total"], 48);

    let runs = harness.api(
        "GET",
        &format!("/reviews/{}/evidence", seeded.review_id),
        None,
    );
    assert_eq!(runs.status, 200, "{}", runs.text());
    // The list's own schema is inline at a path holding `{reviewId}`, which is not a URI a
    // validator will take as a reference, so each item is checked against its named schema
    // and the wrapper by hand; `contract/validate-examples.mjs` checks the whole shape.
    let listed = runs.json();
    assert_eq!(
        listed.as_object().map(|o| o.len()),
        Some(1),
        "only `runs`: {listed}"
    );
    assert_eq!(listed["runs"].as_array().map(Vec::len), Some(1));
    assert_valid("EvidenceRunSummary", &listed["runs"][0]);

    let run = harness.api(
        "GET",
        &format!("/reviews/{}/evidence/2", seeded.review_id),
        None,
    );
    assert_eq!(run.status, 200, "{}", run.text());
    assert_valid("EvidenceRun", &run.json());
    assert_eq!(run.json()["document"]["schema"], "evidence-run/v1");
    assert_eq!(run.json()["files_that_may_have_changed"], json!([]));

    // Marked in the list of the run's copies, it is named to the page.
    let shot = "shots/f1-apply-code-01.png";
    let run = harness.store.get_evidence_run(seeded.review_id, Some(2));
    let list = std::path::PathBuf::from(run.unwrap().dir).join("review-desk-files.json");
    let mut said: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    let files = said["files"].as_array_mut().unwrap();
    let file = files.iter_mut().find(|file| file["path"] == shot);
    file.unwrap()["state"] = json!("may_have_changed");
    std::fs::write(&list, said.to_string()).unwrap();
    let run = harness.api(
        "GET",
        &format!("/reviews/{}/evidence/2", seeded.review_id),
        None,
    );
    assert_eq!(run.json()["files_that_may_have_changed"], json!([shot]));
    assert_eq!(run.json()["files_not_checked"], json!([]));

    // Without that list nothing is known of any of them.
    std::fs::write(&list, "{").unwrap();
    let run = harness.api(
        "GET",
        &format!("/reviews/{}/evidence/2", seeded.review_id),
        None,
    );
    assert_valid("EvidenceRun", &run.json());
    assert_eq!(run.json()["files_that_may_have_changed"], json!([]));
    let unknown = run.json()["files_not_checked"].as_array().unwrap().clone();
    assert!(unknown.contains(&json!(shot)), "{unknown:?}");
}

#[test]
fn the_evidence_run_schema_refuses_a_document_that_is_not_one() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let _dir = common::put_evidence(&harness.store, seeded.review_id, "3f9c2ab");
    let mut run = harness
        .api(
            "GET",
            &format!("/reviews/{}/evidence/2", seeded.review_id),
            None,
        )
        .json();
    run["document"]["run"]["generated_by"] = json!("a sentence, not the object");
    assert_invalid(
        "EvidenceRun",
        &run,
        "generated_by is an object in evidence-run/v1",
    );
}

/// A push after the run: the head moves on the unposted round (DEV-962).
#[test]
fn a_run_behind_the_head_is_stale_and_says_when_files_are_not_known() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let _dir = common::put_evidence(&harness.store, seeded.review_id, "3f9c2ab");
    harness
        .store
        .open_review("acme/portal", 412, "a41c9e2")
        .expect("a push moves the unposted round's head");

    // No commits recorded: the files are not known, and the rows are the open ones and
    // those an open finding cites — what `rerun.py plan` gives with no files.
    let evidence = evidence_of(&harness, seeded.review_id);
    assert_eq!(evidence["stale"], true);
    assert_eq!(evidence["stale_files"], Value::Null);
    assert_eq!(evidence["stale_rows"], json!(["M-8", "M-9"]));
    assert_eq!(
        evidence["stale_flows"],
        json!(["f2-refusals", "f3-loyalty-stub"])
    );

    // With the commits recorded, the files are known, and a flow whose `touches` match
    // brings its rows. `rerun.py plan --changed app/codes.mjs` on this document gives these.
    harness
        .store
        .put_round_commits(
            seeded.review_id,
            &[
                review_desk_store::NewRoundCommit {
                    sha: "3f9c2ab".to_string(),
                    summary: "the run was here".to_string(),
                    committed_at: None,
                    files: vec!["app/server.mjs".to_string()],
                },
                review_desk_store::NewRoundCommit {
                    sha: "a41c9e2".to_string(),
                    summary: "refuse expired codes".to_string(),
                    committed_at: None,
                    files: vec!["app/codes.mjs".to_string()],
                },
            ],
        )
        .expect("recording the round's commits");
    let evidence = evidence_of(&harness, seeded.review_id);
    assert_eq!(evidence["stale_files"], json!(["app/codes.mjs"]));
    assert_eq!(
        evidence["stale_rows"],
        json!(["M-3", "M-4", "M-7", "M-8", "M-9"])
    );
    assert_eq!(
        evidence["stale_flows"],
        json!(["f2-refusals", "f3-loyalty-stub"])
    );
}

#[test]
fn a_finding_serves_the_evidence_it_cites() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let _dir = common::put_evidence(&harness.store, seeded.review_id, "3f9c2ab");
    let finding = harness
        .store
        .list_findings(seeded.review_id)
        .expect("the findings")[0]
        .seq;
    harness
        .store
        .set_finding_evidence_ids(seeded.review_id, finding, &["E-3".into(), "E-1".into()])
        .expect("citing evidence");

    let answer = harness.api("GET", &format!("/reviews/{}", seeded.review_id), None);
    assert_valid("ReviewDetail", &answer.json());
    let served = answer.json()["findings"]
        .as_array()
        .and_then(|all| all.iter().find(|f| f["seq"] == finding).cloned())
        .expect("the finding");
    assert_eq!(served["evidence_ids"], json!(["E-3", "E-1"]));
}

#[test]
fn a_named_file_is_served_and_nothing_else_is() {
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    drop(common::put_evidence(
        &harness.store,
        seeded.review_id,
        "3f9c2ab",
    ));
    // The copies, which are what is served: the folder the run was made in is gone.
    let run = harness.store.get_evidence_run(seeded.review_id, Some(2));
    let dir = std::path::PathBuf::from(run.unwrap().dir);
    let base = format!("/reviews/{}/evidence/2/files", seeded.review_id);

    let shot = harness.api("GET", &format!("{base}/shots/f1-apply-code-01.png"), None);
    assert_eq!(shot.status, 200, "{}", shot.text());
    assert_eq!(shot.header("content-type"), Some("image/png"));
    // Its own policy, in place of the pages'.
    assert_eq!(
        shot.header("content-security-policy"),
        Some("sandbox; default-src 'none'")
    );
    assert_eq!(shot.header("x-content-type-options"), Some("nosniff"));

    // A file in the directory the document does not name.
    std::fs::write(dir.join("secret.txt"), "not evidence").unwrap();
    // A named file replaced by a link that leads out of the directory.
    let outside = tempfile::TempDir::new().unwrap();
    std::fs::write(outside.path().join("passwd"), "root").unwrap();
    std::fs::remove_file(dir.join("shots/f1-apply-code-01.png")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        outside.path().join("passwd"),
        dir.join("shots/f1-apply-code-01.png"),
    )
    .unwrap();

    for path in [
        "secret.txt",
        "../../../../etc/passwd",
        "shots/..%2F..%2F..%2Fetc%2Fpasswd",
        "%2e%2e/%2e%2e/etc/passwd",
        "shots/f1-apply-code-01.png",
        "shots/f1-apply-code-02.png",
    ] {
        let answer = harness.api("GET", &format!("{base}/{path}"), None);
        assert_eq!(
            answer.status,
            404,
            "{path} answered {}: {}",
            answer.status,
            answer.text()
        );
    }

    let other_run = harness.api(
        "GET",
        &format!(
            "/reviews/{}/evidence/9/files/shots/f1-apply-code-01.png",
            seeded.review_id
        ),
        None,
    );
    assert_eq!(other_run.status, 404);
}

/// The rulebook's rules arrive on the same page, and one that cannot be read says so rather
/// than reading as a repository with no rules.
#[test]
fn the_rulebooks_rules_validate_and_a_failure_is_said() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().expect("a temporary directory");
    let program = directory.path().join("rulebook");
    let answers = |printed: &str| {
        std::fs::write(&program, format!("#!/bin/sh\ncat <<'X'\n{printed}\nX\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let harness = common::start_reading_rules_from(&program);

    let rule = |key: &str, state: &str| {
        format!(
            r#"{{"key":"{key}","state":"{state}","statement":"s","prevents":"p","scope":"everywhere","stages":["review"],"evidence":[{{}},{{}}],"applied":[],"hindered":[]}}"#
        )
    };
    answers(&format!(
        r#"{{"list":[{},{},{}]}}"#,
        rule("R1", "active"),
        rule("R2", "proposed"),
        rule("R3", "retired")
    ));
    let page = harness.api("GET", "/rules?repo=acme/portal", None).json();
    assert_valid("RulesPage", &page);
    assert_eq!(page["rulebook"]["active"][0]["key"], "R1");
    assert_eq!(page["rulebook"]["active"][0]["evidence"], 2);
    assert_eq!(page["rulebook"]["proposed"][0]["key"], "R2");

    answers(r#"{"error":"it is locked"}"#);
    let page = harness.api("GET", "/rules", None).json();
    assert_valid("RulesPage", &page);
    assert_eq!(page["rulebook"]["problem"], "it is locked");

    std::fs::remove_file(&program).unwrap();
    let page = harness.api("GET", "/rules", None).json();
    assert_valid("RulesPage", &page);
    assert!(
        page["rulebook"].is_null(),
        "no rulebook is not a failure: {page}"
    );
}

/// A server whose `gh` says that `author` opened the pull request and `account` asks.
fn start_with_whose(author: i64, account: i64) -> (common::Harness, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("whose.json");
    let answer = json!({ "data": {
        "viewer": { "login": "me", "databaseId": account },
        "repository": { "pullRequest": {
            "headRefOid": "9535132",
            "viewerDidAuthor": author == account,
            "author": { "login": "author", "databaseId": author },
        } },
    } });
    std::fs::write(&file, answer.to_string()).unwrap();
    let github = review_desk_harvest::recorded::Recorded::nothing().with("whose", &file);
    (common::start(github), dir)
}

/// DEV-2124: the page's answer, and the two sign-offs that GitHub would not take.
#[test]
fn an_own_pull_request_takes_only_a_comment() {
    let whose = |harness: &common::Harness, review: i64| {
        let answer = harness.api("GET", &format!("/reviews/{review}/whose"), None);
        assert_eq!(answer.status, 200, "{}", answer.text());
        assert_valid("WhosePullRequest", &answer.json());
        answer.json()["whose"].clone()
    };
    let sign = |harness: &common::Harness, review: i64, path: &str, body: &str| {
        harness
            .api(
                "POST",
                &format!("/reviews/{review}/draft/{path}"),
                Some(body),
            )
            .status
    };

    let (own, _dir) = start_with_whose(11, 11);
    let review = common::seed(&own.store).review_id;
    assert_eq!(whose(&own, review), "yours");
    for event in ["request_changes", "approve"] {
        let body = format!(r#"{{"event":"{event}"}}"#);
        assert_eq!(sign(&own, review, "approve", &body), 409, "{event}");
    }
    assert_eq!(sign(&own, review, "ticket-and-approve", "{}"), 409);
    let draft = own.store.get_draft(review).unwrap();
    assert_eq!(draft.status, review_desk_store::DraftStatus::Ready);
    assert_eq!(sign(&own, review, "approve", r#"{"event":"comment"}"#), 200);

    let (other, _dir) = start_with_whose(22, 11);
    let review = common::seed(&other.store).review_id;
    assert_eq!(whose(&other, review), "somebody_elses");
    assert_eq!(
        sign(&other, review, "approve", r#"{"event":"approve"}"#),
        200
    );

    let unknown = common::start_with_no_github();
    let review = common::seed(&unknown.store).review_id;
    assert_eq!(whose(&unknown, review), "unknown");
    assert_eq!(
        sign(&unknown, review, "approve", r#"{"event":"approve"}"#),
        200
    );
}

/// A GitHub that counts how often it is asked whose a pull request is, and does not know.
struct CountsWhose(
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    review_desk_harvest::recorded::Recorded,
);

impl review_desk_harvest::GitHub for CountsWhose {
    fn pull_request(
        &self,
        repo: &str,
        pr: i64,
    ) -> review_desk_harvest::Result<review_desk_harvest::PullRequest> {
        self.1.pull_request(repo, pr)
    }
    fn review_threads(
        &self,
        repo: &str,
        pr: i64,
    ) -> review_desk_harvest::Result<Vec<review_desk_harvest::ReviewThread>> {
        self.1.review_threads(repo, pr)
    }
    fn compare(
        &self,
        repo: &str,
        base: &str,
        head: &str,
    ) -> review_desk_harvest::Result<review_desk_harvest::Comparison> {
        self.1.compare(repo, base, head)
    }
    fn commit(
        &self,
        repo: &str,
        sha: &str,
    ) -> review_desk_harvest::Result<review_desk_harvest::CommitFiles> {
        self.1.commit(repo, sha)
    }
    fn blob(
        &self,
        repo: &str,
        commit: &str,
        path: &str,
    ) -> review_desk_harvest::Result<review_desk_harvest::BlobAt> {
        self.1.blob(repo, commit, path)
    }
    fn whose(
        &self,
        repo: &str,
        pr: i64,
    ) -> review_desk_harvest::Result<review_desk_harvest::Whose> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.1.whose(repo, pr)
    }
}

/// `gh` may take longer than the page waits, and a sign-off that counts would then look as if
/// it had failed. So a sign-off never asks GitHub.
#[test]
fn a_sign_off_does_not_wait_for_github() {
    for (path, body) in [
        ("approve", r#"{"event":"request_changes"}"#),
        ("approve", r#"{"event":"approve"}"#),
        ("approve", r#"{"event":"comment"}"#),
        ("ticket-and-approve", "{}"),
    ] {
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let nothing = review_desk_harvest::recorded::Recorded::nothing();
        let harness = common::start(CountsWhose(asked.clone(), nothing));
        let review = common::seed(&harness.store).review_id;
        let answer = harness.api(
            "POST",
            &format!("/reviews/{review}/draft/{path}"),
            Some(body),
        );
        assert_eq!(answer.status, 200, "{path} {body}: {}", answer.text());
        let asks = asked.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(asks, 0, "{path} {body} asked GitHub");
    }
}
