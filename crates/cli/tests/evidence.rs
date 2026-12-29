//! `evidence put` and `evidence show` — DEV-1549.

mod common;

use std::path::PathBuf;

use common::{open_review, Desk};

const HEAD_1: &str = "9803f33";

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../store/tests/fixtures/evidence")
        .join(name)
}

fn put(review: &str, file: &std::path::Path) -> Vec<String> {
    [
        "evidence",
        "put",
        "--review",
        review,
        "--file",
        file.to_str().unwrap(),
    ]
    .map(str::to_string)
    .to_vec()
}

fn refs(arguments: &[String]) -> Vec<&str> {
    arguments.iter().map(String::as_str).collect()
}

#[test]
fn both_examples_come_back_byte_for_byte() {
    for (name, head, n) in [
        ("synthetic.run-1.evidence.json", HEAD_1, 1),
        ("synthetic.evidence.json", "9cf7e93", 2),
    ] {
        let desk = Desk::new();
        let review = open_review(&desk, "example/larder", "42", head);
        let file = example(name);
        let recorded = desk.json(&refs(&put(&review, &file)));
        assert_eq!(recorded["evidence"]["run_n"], n);

        let written = std::fs::read_to_string(&file).unwrap();
        let shown = desk.run(&["evidence", "show", "--review", &review, "--json"]);
        assert!(
            shown.contains(written.trim()),
            "{name} is not in the answer as written"
        );
        // And it is still one document, with the counted columns beside it.
        let answer: serde_json::Value = serde_json::from_str(&shown).unwrap();
        assert_eq!(answer["evidence"]["document"]["schema"], "evidence-run/v1");
        assert_eq!(answer["evidence"]["head_sha"], head);
    }
}

#[test]
fn a_refused_put_exits_1_and_records_nothing() {
    let desk = Desk::new();
    let review = open_review(&desk, "example/larder", "42", HEAD_1);
    let off_head = desk.refused_json(&refs(&put(&review, &example("synthetic.evidence.json"))));
    assert_eq!(off_head["error"]["code"], "evidence_off_head");

    let written = std::fs::read_to_string(example("synthetic.run-1.evidence.json")).unwrap();
    let mut leaky: serde_json::Value = serde_json::from_str(&written).unwrap();
    leaky["evidence"][0]["http"]["request"]["headers"]["Authorization"] =
        "Bearer not-a-real-token-000".into();
    let file = desk.write_file("leaky.json", &leaky.to_string());
    let secret = desk.refused_json(&refs(&put(&review, &file)));
    assert_eq!(secret["error"]["code"], "secret_in_evidence");
    let said = secret["error"]["message"].as_str().unwrap();
    assert!(
        said.contains("$.evidence[0].http.request.headers.Authorization"),
        "{said}"
    );

    let none = desk.refused_json(&["evidence", "show", "--review", &review]);
    assert_eq!(none["error"]["code"], "not_found");
}

#[test]
fn standard_input_needs_a_directory() {
    let desk = Desk::new();
    let review = open_review(&desk, "example/larder", "42", HEAD_1);
    let file = example("synthetic.run-1.evidence.json");
    let from_stdin = |extra: &[&str]| {
        desk.command()
            .args(["evidence", "put", "--review", &review, "--file", "-"])
            .args(extra)
            .write_stdin(std::fs::read_to_string(&file).unwrap())
            .assert()
    };
    from_stdin(&[]).code(1);
    from_stdin(&["--dir", desk.dir().to_str().unwrap()]).success();
}

#[test]
fn finding_edit_replaces_what_a_finding_cites() {
    let desk = Desk::new();
    let review = open_review(&desk, "example/larder", "42", "9cf7e93");
    desk.json(&refs(&put(&review, &example("synthetic.evidence.json"))));

    desk.command()
        .args([
            "finding",
            "add",
            "--review",
            &review,
            "--file",
            "-",
            "--evidence",
            "E-1",
        ])
        .write_stdin(r#"{"lens":"the run","severity":"should","claim":"the message is generic"}"#)
        .assert()
        .success();
    fn edit<'a>(review: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
        let mut arguments = vec!["finding", "edit", "--review", review, "--finding", "1"];
        arguments.extend_from_slice(extra);
        arguments
    }
    let edited = desk.json(&edit(&review, &["--evidence", "E-3", "--evidence", "E-2"]));
    assert_eq!(
        edited["finding"]["evidence_ids"],
        serde_json::json!(["E-3", "E-2"])
    );

    let refused = desk.refused_json(&edit(&review, &["--evidence", "E-999"]));
    assert_eq!(refused["error"]["code"], "unknown_parent");

    assert!(desk
        .run(&edit(&review, &["--clear-evidence"]))
        .contains("cites no evidence"));
    // One or the other, never neither.
    desk.command().args(edit(&review, &[])).assert().code(1);
}

/// **The folder is gone when the command has ended**, as the one that the Millryte app makes
/// for the files of a call from another Mac.
#[test]
fn files_that_came_from_another_mac_are_kept_beside_the_store() {
    let laptop = r#"{"format":1,"mac":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","mac_name":"Laptop","here":false,"sign_off":false}"#;
    let desk = Desk::new();
    let review = open_review(&desk, "example/larder", "42", HEAD_1);
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("evidence.json");
    let written = std::fs::read_to_string(example("synthetic.run-1.evidence.json")).unwrap();
    std::fs::write(&file, &written).unwrap();
    let files = review_desk_store::evidence::named_files(&serde_json::from_str(&written).unwrap());
    let put = || {
        desk.command()
            .env("MILLRYTE_CALLER", laptop)
            .args(put(&review, &file))
            .output()
            .unwrap()
    };
    assert_eq!(put().status.code(), Some(1), "its files are not there");

    for name in &files {
        let path = folder.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, name).unwrap();
    }
    let done = put();
    assert!(done.status.success(), "{done:?}");
    drop(folder);
    let store = desk.store();
    for name in &files {
        let kept = store
            .evidence_file(review.parse().unwrap(), 1, name)
            .unwrap();
        assert_eq!(&std::fs::read_to_string(kept).unwrap(), name);
    }
}

/// Every file that a document names, made in a folder.
fn folder_with_files(desk: &Desk, document: &str) -> PathBuf {
    let folder = desk.dir().join("made");
    let value: serde_json::Value = serde_json::from_str(document).unwrap();
    for item in value["evidence"].as_array().unwrap() {
        for file in [&item["file"], &item["thumb"]] {
            let Some(file) = file.as_str() else { continue };
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file).unwrap();
        }
    }
    let file = folder.join("evidence.json");
    std::fs::write(&file, document).unwrap();
    file
}

#[test]
fn put_says_what_it_copied_and_gather_says_it_again() {
    let desk = Desk::new();
    let review = open_review(&desk, "example/larder", "42", HEAD_1);
    let written = std::fs::read_to_string(example("synthetic.run-1.evidence.json")).unwrap();
    let none = desk.run(&refs(&put(
        &review,
        &example("synthetic.run-1.evidence.json"),
    )));
    assert!(none.contains("no file was copied"), "{none}");
    let lost = desk.json(&["evidence", "gather"]);
    assert_eq!(lost["runs"][0]["outcome"], "none_there");
    assert_eq!(lost["runs"][0]["files"][0]["state"], "not_kept");

    let file = folder_with_files(&desk, &written);
    let said = desk.run(&refs(&put(&review, &file)));
    assert!(said.contains("files copied beside the store"), "{said}");
    assert!(!said.contains("not copied"), "{said}");

    let told = desk.json(&["evidence", "gather"]);
    assert_eq!(told["runs"][0]["outcome"], "already_copied");
    assert_eq!(told["runs"][0]["files"][0]["state"], "kept");
    let plain = desk.run(&["evidence", "gather"]);
    assert!(plain.contains("copied before, from "), "{plain}");
    assert!(
        plain.contains("0 copied that may have changed, 0 not copied"),
        "{plain}"
    );

    let lost = told["runs"][0]["files"][0]["path"].as_str().unwrap();
    std::fs::remove_file(file.parent().unwrap().join(lost)).unwrap();
    let refused = desk.refused_json(&refs(&put(&review, &file)));
    assert_eq!(refused["error"]["code"], "evidence_only_in_copy");

    let copies = std::fs::read_dir(desk.dir().join("evidence-files")).unwrap();
    let copy = copies.flatten().next().unwrap().path();
    std::fs::write(copy.join("review-desk-files.json"), "{").unwrap();
    let ended = |arguments: &[&str]| {
        let output = desk.command().args(arguments).assert().code(2);
        String::from_utf8(output.get_output().stdout.clone()).unwrap()
    };
    let told: serde_json::Value =
        serde_json::from_str(&ended(&["evidence", "gather", "--json"])).unwrap();
    assert_eq!(told["runs"][0]["outcome"], "failed");
    let plain = ended(&["evidence", "gather"]);
    let last = plain.trim_end().lines().last().unwrap();
    assert!(
        last.starts_with("failed, run it again: evidence run 1"),
        "{last}"
    );
}
