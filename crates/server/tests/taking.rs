//! The page shows who took a review, and the developer releases it there -- DEV-2002.
//! `tests/developer.rs` holds that the release needs the developer's cookie.

mod common;

use review_desk_store::{Caller, CallingMac, ReviewFacts};
use serde_json::{json, Value};

fn laptop() -> Caller {
    Caller {
        mac: Some(CallingMac {
            id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            name: "Laptop".to_string(),
            here: false,
            sign_off: false,
        }),
        project: Some("bakery".to_string()),
        workspace: Some("9f2c1a7b".to_string()),
        session: Some("s-b".to_string()),
    }
}

#[test]
fn the_page_shows_which_mac_has_a_review_and_releases_it() {
    let harness = common::start_with_no_github();
    let id = common::seed(&harness.store).review_id;
    let page = format!("/reviews/{id}");
    assert_eq!(harness.api("GET", &page, None).json()["taken"], Value::Null);

    let took = harness
        .store
        .take_review(id, &laptop(), &ReviewFacts::default(), None)
        .unwrap()
        .taken;
    let shown = harness.api("GET", &page, None).json()["taken"].clone();
    assert_eq!(
        (&shown["id"], &shown["mac_name"]),
        (&json!(took.id), &json!("Laptop"))
    );
    assert_eq!(shown.get("mac"), None, "the Mac's key stays off the page");

    let release = |taking: i64| {
        let body = json!({ "taking_id": taking }).to_string();
        harness.api("POST", &format!("{page}/release"), Some(&body))
    };
    // A page that drew another taking releases nothing.
    let stale = release(took.id + 1);
    assert_eq!(stale.status, 409, "{}", stale.text());
    assert_eq!(stale.json()["code"], "changed_since_shown");
    assert!(harness.store.taken(id, &laptop()).unwrap().is_some());

    let released = release(took.id);
    assert_eq!(released.status, 200, "{}", released.text());
    assert_eq!(released.json()["released"], shown);
    assert_eq!(harness.api("GET", &page, None).json()["taken"], Value::Null);
    assert_eq!(
        release(took.id).status,
        409,
        "a second click releases nothing"
    );
}

/// The app says in a header which Mac a page is open on. The sign-in is right in every case.
#[test]
fn a_mac_that_may_not_sign_off_releases_nothing_and_an_unreadable_one_is_refused() {
    let harness = common::start_with_no_github();
    let id = common::seed(&harness.store).review_id;
    let took = harness
        .store
        .take_review(id, &laptop(), &ReviewFacts::default(), None)
        .unwrap()
        .taken;
    let path = format!("/api/v1/reviews/{id}");
    let cookie = format!("rd_developer={}", harness.cookie);
    let host = harness.running.base().replace("http://", "");
    let host = host.trim_end_matches('/');
    let ask = |method: &str, path: &str, callers: &[&str]| {
        let mut headers = vec![
            ("Host", host),
            ("Content-Type", "application/json"),
            ("Cookie", cookie.as_str()),
        ];
        headers.extend(callers.iter().map(|caller| ("Millryte-Caller", *caller)));
        let body = json!({ "taking_id": took.id }).to_string();
        harness.raw(method, path, &headers, (method == "POST").then_some(&*body))
    };
    let release = format!("{path}/release");
    let may_not = r#"{"format":1,"mac":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","mac_name":"Laptop","here":false,"sign_off":false}"#;
    let unsaid = r#"{"format":1,"mac":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","mac_name":"Laptop","here":false}"#;
    let may = r#"{"format":1,"mac":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","mac_name":"Laptop","here":false,"sign_off":true}"#;

    for caller in [may_not, unsaid] {
        let refused = ask("POST", &release, &[caller]);
        assert_eq!(refused.status, 403, "{}", refused.text());
        assert_eq!(refused.json()["code"], "no_sign_off_right");
        let shown = ask("GET", &path, &[caller]).json();
        assert_eq!(shown["release_refused"], refused.json()["message"]);
    }
    for callers in [&["{"][..], &[""], &["{}"], &[may, may]] {
        for (method, path) in [("POST", &release), ("GET", &path)] {
            assert_eq!(ask(method, path, callers).status, 400, "{callers:?}");
        }
    }
    assert!(harness.store.taken(id, &laptop()).unwrap().is_some());

    // The right alone gives nothing, and with the sign-in it is enough.
    assert_eq!(
        ask("GET", &path, &[may]).json()["release_refused"],
        Value::Null
    );
    let body = json!({ "taking_id": took.id }).to_string();
    let headers = [
        ("Host", host),
        ("Content-Type", "application/json"),
        ("Millryte-Caller", may),
    ];
    let unsigned = harness.raw("POST", &release, &headers, Some(&body));
    assert_eq!(unsigned.status, 401, "{}", unsigned.text());
    assert_eq!(ask("POST", &release, &[may]).status, 200);
}
