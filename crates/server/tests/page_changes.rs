//! `docs/page-changes.txt` names every change that a page can ask this server for, and a
//! refusal that says "nothing was done" is only ever given before anything is written.
//!
//! Millryte compares the file with the changes that it passes on from another Mac, and takes a
//! `401`, `403`, `413` or `415` of this server as "nothing was done".

mod common;

use review_desk_server::route::Operation;
use review_desk_server::API_PREFIX;

const FILE: &str = include_str!("../../../docs/page-changes.txt");
const SERVER: &str = include_str!("../src/lib.rs");

/// The number in a path is named after what stands before it.
fn with_names(route: &str) -> String {
    let mut before = "";
    let mut parts = Vec::new();
    for part in route.split('/') {
        parts.push(match (part, before) {
            ("1", "reviews" | "rules") => "{id}",
            ("1", "findings" | "messages") => "{seq}",
            ("1", "suggestions") => "{suggestion}",
            ("1", "versions") => "{version}",
            ("1", _) => panic!("give the number after {before:?} in {route} a name here"),
            _ => part,
        });
        before = part;
    }
    parts.join("/")
}

/// The changes that `answer` in `src/lib.rs` takes beside the operations.
fn beside_the_operations() -> Vec<String> {
    SERVER
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .filter_map(|line| {
            let (_, rest) = line.split_once("path == \"")?;
            let (path, rest) = rest.split_once('"')?;
            if rest.contains(r#"matches!(method.as_str(), "GET" | "HEAD")"#) {
                return None;
            }
            let (_, method) = rest
                .split_once("method == \"")
                .unwrap_or_else(|| panic!("which method does this take? {line}"));
            Some(format!("{} {path}", method.split('"').next().unwrap()))
        })
        .collect()
}

/// What `answer` does with a path beside comparing it whole.
const OTHER_USES: [&str; 4] = [
    "let path = parts.uri.path().to_string();",
    "if let Some(rest) = api_path(&path) {",
    "page_response(&path)",
    r#""{method} {path} is not an endpoint; the API is under {API_PREFIX}""#,
];

/// A path compared in any other way would be a change that the file misses without a word.
#[test]
fn every_path_is_compared_in_the_way_that_this_test_reads() {
    let (_, answer) = SERVER.split_once("async fn answer(").unwrap();
    let (answer, _) = answer.split_once("\n}\n").unwrap();
    let others: Vec<&str> = answer
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("path") && !line.starts_with("//"))
        .filter(|line| !line.starts_with("if path == \""))
        .collect();
    assert_eq!(others, OTHER_USES);
}

fn changes() -> Vec<String> {
    let mut all: Vec<String> = Operation::ALL
        .iter()
        .map(|operation| operation.route())
        .filter(|route| !route.starts_with("GET "))
        .map(|route| {
            let (method, path) = route.split_once(' ').unwrap();
            format!("{method} {API_PREFIX}{}", with_names(path))
        })
        .chain(beside_the_operations())
        .collect();
    all.sort();
    all
}

#[test]
fn the_file_names_every_change() {
    assert_eq!(beside_the_operations(), ["POST /use"]);
    let should_be = changes().join("\n") + "\n";
    assert_eq!(
        FILE, should_be,
        "docs/page-changes.txt is old. It should be:\n{should_be}"
    );
}

/// Every line of the file, sent so that it gets each of these answers that it can give. A wrong
/// content type is a `400` here, so there is no `415`. `403` `wrong_address` comes only when the
/// app runs the server: `crates/cli/tests/from_app.rs` has that half.
#[test]
fn a_refusal_that_says_nothing_was_done_comes_before_any_write() {
    let laptop = "b".repeat(64);
    let may_not = format!(
        r#"{{"format":1,"mac":"{laptop}","mac_name":"Laptop","here":false,"sign_off":false}}"#
    );
    let harness = common::start_with_no_github();
    let seeded = common::seed(&harness.store);
    let base = harness.running.base();
    let host = base.trim_start_matches("http://").to_string();
    let signed_in = format!("rd_developer={}", harness.cookie);

    let send = |method: &str, path: &str, more: &[(&str, &str)], body: Option<&str>| {
        let mut headers = vec![
            ("Host", host.as_str()),
            ("Origin", base.as_str()),
            ("Content-Type", "application/json"),
        ];
        headers.extend(more);
        harness.raw(method, path, &headers, body)
    };
    // The name of the Mac that asks is kept before anything is refused. That is no change that
    // somebody asked for, so it is kept here before the first look.
    let known = send(
        "GET",
        "/api/v1/inbox",
        &[("Millryte-Caller", &may_not)],
        None,
    );
    assert_eq!(known.status, 200, "{}", known.text());
    let before = harness.everything();

    let free: Vec<String> = Operation::ALL
        .iter()
        .filter(|operation| !operation.needs_sign_off_right())
        .map(|operation| operation.route())
        .filter(|route| !route.starts_with("GET "))
        .map(|route| with_names(&route).replacen(' ', &format!(" {API_PREFIX}"), 1))
        .collect();
    let (mut unsigned, mut without_right, mut too_large) = (0, 0, 0);
    for line in FILE.lines() {
        let (method, path) = line.split_once(' ').unwrap();
        let id = if path.contains("/rules/") {
            seeded.rule_id
        } else {
            seeded.review_id
        };
        let path = path
            .replace("{id}", &id.to_string())
            .replace("{seq}", "1")
            .replace("{suggestion}", "1")
            .replace("{version}", "1");
        let refused = |status: u16, more: &[(&str, &str)]| {
            // What a sign-in sends. Any other change is refused before its body is read.
            let answer = send(method, &path, more, Some(r#"{"token":"0"}"#));
            assert_eq!(answer.status, status, "{line}: {}", answer.text());
            assert_eq!(
                harness.everything(),
                before,
                "{line} wrote before a {status}"
            );
        };

        // `/use` needs neither a sign-in nor the right.
        if path != "/use" {
            refused(401, &[]);
            unsigned += 1;
        }
        if path != "/use" && !free.iter().any(|one| one == line) {
            refused(
                403,
                &[("Cookie", &signed_in), ("Millryte-Caller", &may_not)],
            );
            without_right += 1;
        }
        let answer = announcing_too_much(&harness, method, &path, &signed_in);
        assert!(answer.starts_with("HTTP/1.1 413 "), "{line}: {answer}");
        assert_eq!(harness.everything(), before, "{line} wrote before a 413");
        too_large += 1;
    }
    let lines = changes().len();
    assert_eq!(
        (unsigned, without_right, too_large),
        (lines - 1, lines - 5, lines)
    );
}

/// Only the head is sent: the length that it states is enough to be refused.
fn announcing_too_much(
    harness: &common::Harness,
    method: &str,
    path: &str,
    cookie: &str,
) -> String {
    use std::io::{Read, Write};

    let base = harness.running.base();
    let host = base.trim_start_matches("http://");
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {base}\r\nCookie: {cookie}\r\n\
         Content-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        4 * 1024 * 1024 + 1
    );
    let mut socket = std::net::TcpStream::connect(host).unwrap();
    socket
        .set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    socket.write_all(head.as_bytes()).unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).expect("an answer");
    answer
}
