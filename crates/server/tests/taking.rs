//! The page shows who took a review, and the developer releases it there -- DEV-2002.
//! `tests/developer.rs` holds that the release needs the developer's cookie.

mod common;

use review_desk_store::{Caller, CallingMac, ReviewFacts};
use serde_json::{json, Value};

fn laptop() -> Caller {
    Caller {
        mac: Some(CallingMac {
            id: "key-b".to_string(),
            name: "Laptop".to_string(),
            here: false,
        }),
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
