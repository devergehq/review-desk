//! Signing off a review commits its cited screenshots to `pr-assets` — DEV-1554.
//!
//! **No network and no GitHub.** `gh` is a fake that records what it was sent, and the
//! `pr-assets` remote is a bare repository in the test's own directory, named by
//! `REVIEW_DESK_PR_ASSETS_REMOTE`. The three acceptance criteria, in order: signing off a
//! draft with one cited screenshot commits exactly that image and the review links it raw;
//! nothing is committed before sign-off; and a screenshot whose item fails the secret check
//! is not attached.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{open_review, Desk};
use review_desk_store::{Actor, NewDraft, NewDraftSection, ReviewEvent};
use serde_json::Value;

const HEAD: &str = "9cf7e93";
/// E-5 in the synthetic run: "After Apply", run 1 at 9803f33.
const SHOT: &str = "E-5";
const ASSET: &str = "pr-42/E-5-after-apply.png";
const RAW: &str =
    "https://raw.githubusercontent.com/example/larder/pr-assets/pr-42/E-5-after-apply.png";
/// Not a real picture; the bytes only have to come back the same.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot-a-real-image";

fn git_path() -> PathBuf {
    let out = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    PathBuf::from(String::from_utf8(out.stdout).unwrap().trim())
        .parent()
        .unwrap()
        .to_path_buf()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A review of example/larder#42 with the synthetic run put, its screenshot on disk, one
/// finding citing it, and that finding's draft approved. The review's id, and the run's dir.
fn signed_off(desk: &Desk) -> (String, PathBuf) {
    let (review, run) = cited(desk, None);
    approve(desk, &review).expect("the draft composes and is approved");
    (review, run)
}

/// The review with its run and its finding, before any draft; with `ticket`, opened on it.
fn cited(desk: &Desk, ticket: Option<&str>) -> (String, PathBuf) {
    let run = desk.dir().join("run");
    std::fs::create_dir_all(run.join("shots")).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../store/tests/fixtures/evidence/synthetic.evidence.json"),
        run.join("evidence.json"),
    )
    .unwrap();
    std::fs::write(run.join("shots/f1-apply-code-03.png"), PNG).unwrap();

    let review = match ticket {
        None => open_review(desk, "example/larder", "42", HEAD),
        Some(key) => desk.run(&[
            "review",
            "open",
            "--repo",
            "example/larder",
            "--pr",
            "42",
            "--head",
            HEAD,
            "--ticket",
            key,
        ]),
    };
    desk.command()
        .args(["evidence", "put", "--review", &review, "--file"])
        .arg(run.join("evidence.json"))
        .assert()
        .success();
    desk.command()
        .args([
            "finding",
            "add",
            "--review",
            &review,
            "--file",
            "-",
            "--evidence",
            SHOT,
        ])
        .write_stdin(
            r#"{"lens":"correctness","severity":"should","claim":"The discount applies twice"}"#,
        )
        .assert()
        .success();
    (review, run)
}

/// Write the draft that posts the finding, and approve it.
fn approve(desk: &Desk, review: &str) -> review_desk_store::Result<()> {
    let id: i64 = review.parse().unwrap();
    let store = desk.store();
    store.put_draft(
        id,
        NewDraft::composed(vec![NewDraftSection::finding(
            1,
            "The discount applies twice",
            "Applying SAVE10 twice takes 20% off.",
        )]),
    )?;
    let shown = store.draft_shown(id)?;
    store.approve_draft(id, ReviewEvent::RequestChanges, Actor::Developer, &shown)?;
    Ok(())
}

/// A fake `gh` that records the review it is sent and answers with an id.
fn fake_gh(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = bin.join("gh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n/bin/cat > '{}/payload.json'\necho '{{\"id\": 77, \"state\": \"CHANGES_REQUESTED\"}}'\n",
            bin.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

fn bare(desk: &Desk) -> PathBuf {
    let remote = desk.dir().join("remote.git");
    Command::new("git")
        .args(["init", "-q", "--bare"])
        .arg(&remote)
        .status()
        .unwrap();
    remote
}

fn post(desk: &Desk, review: &str, bin: &Path, remote: &Path) -> assert_cmd::assert::Assert {
    desk.command()
        .env(
            "PATH",
            format!("{}:{}", bin.display(), git_path().display()),
        )
        .env("HOME", desk.dir())
        .env("REVIEW_DESK_PR_ASSETS_REMOTE", remote)
        .env("GIT_AUTHOR_NAME", "Reviewer")
        .env("GIT_AUTHOR_EMAIL", "reviewer@example.test")
        .env("GIT_COMMITTER_NAME", "Reviewer")
        .env("GIT_COMMITTER_EMAIL", "reviewer@example.test")
        .args([
            "post",
            review,
            "--session",
            "session-1",
            "--go-ahead-at",
            "1763700000",
            "--json",
        ])
        .assert()
}

fn sent(bin: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(bin.join("payload.json")).unwrap()).unwrap()
}

#[test]
fn signing_off_commits_exactly_the_cited_screenshot_and_the_review_links_it_raw() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, run) = signed_off(&desk);

    // Approved, and still nothing on the branch: the commit is the post's.
    assert_eq!(git(&remote, &["branch", "--list", "pr-assets"]), "");

    let bin = fake_gh(desk.dir());
    let done: Value = serde_json::from_slice(
        &post(&desk, &review, &bin, &remote)
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(
        done["screenshots"]["paths"],
        serde_json::json!([ASSET]),
        "{done}"
    );

    let tree = git(&remote, &["ls-tree", "-r", "--name-only", "pr-assets"]);
    assert_eq!(
        tree.lines().collect::<Vec<_>>(),
        [ASSET],
        "exactly the one image"
    );
    let held = Command::new("git")
        .arg("-C")
        .arg(&remote)
        .args(["show", &format!("pr-assets:{ASSET}")])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(
        held,
        std::fs::read(run.join("shots/f1-apply-code-03.png")).unwrap()
    );

    let body = sent(&bin)["body"].as_str().unwrap().to_string();
    assert!(
        body.contains(&format!("![{SHOT} · After Apply]({RAW})")),
        "{body}"
    );
    assert!(body.contains("<sub>E-5 · run 1 at 9803f33</sub>"), "{body}");
    assert!(
        !body.contains("claude.ai/artifact"),
        "never the run's page as the source"
    );
}

#[test]
fn nothing_is_committed_before_sign_off() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, _) = signed_off(&desk);
    let id: i64 = review.parse().unwrap();

    // Put, cited, drafted, shown and approved: every step short of the post.
    let store = desk.store();
    assert!(store
        .posted_shots(id)
        .unwrap()
        .iter()
        .all(|shot| shot.attached()));
    assert!(store.draft_threads(id).unwrap().is_empty());
    assert_eq!(
        git(&remote, &["for-each-ref"]),
        "",
        "the remote holds no ref at all"
    );
}

#[test]
fn a_screenshot_whose_item_fails_the_secret_check_is_not_attached_and_is_named() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, _) = signed_off(&desk);
    let id: i64 = review.parse().unwrap();

    // `evidence put` refuses a document holding a credential, so a stored item can only
    // come to hold one under the store, as here; the check at post holds anyway.
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute(
            "UPDATE evidence_runs SET document = replace(document, \
             '\"caption\": \"After Apply\"', \
             '\"caption\": \"After Apply\", \"target\": \"postgres://app:pw@db/x\"') \
             WHERE review_id = ?1",
            [id],
        )
        .unwrap();

    let shots = desk.store().posted_shots(id).unwrap();
    assert_eq!(shots.len(), 1);
    assert!(!shots[0].attached());
    assert!(
        shots[0].refused.as_deref().unwrap().contains("target"),
        "named where: {:?}",
        shots[0].refused
    );

    // The draft no longer composes to what was approved, so the post refuses, and still
    // nothing is committed or sent.
    let bin = fake_gh(desk.dir());
    post(&desk, &review, &bin, &remote).code(1);
    assert!(
        !bin.join("payload.json").exists(),
        "GitHub was sent nothing"
    );
    assert_eq!(git(&remote, &["for-each-ref"]), "");
}

/*
 * **The folder is the repository's style**, set once: tc-portal and tc-price-book file their
 * images under the ticket key, Fini under `pr-<n>`. DEV-1555 names
 * `pr-assets/FUE-1971/E-<id>-<slug>.png` for tc-price-book.
 */
#[test]
fn a_ticket_repository_files_the_screenshot_under_the_ticket_key() {
    let desk = Desk::new();
    let remote = bare(&desk);
    desk.run(&[
        "repo",
        "pr-assets",
        "--repo",
        "example/larder",
        "--folder",
        "ticket",
    ]);
    let (review, _) = cited(&desk, Some("FUE-1971"));
    approve(&desk, &review).unwrap();

    let bin = fake_gh(desk.dir());
    post(&desk, &review, &bin, &remote).success();
    let tree = git(&remote, &["ls-tree", "-r", "--name-only", "pr-assets"]);
    assert_eq!(
        tree.lines().collect::<Vec<_>>(),
        ["FUE-1971/E-5-after-apply.png"]
    );
    let body = sent(&bin)["body"].as_str().unwrap().to_string();
    assert!(
        body.contains("/pr-assets/FUE-1971/E-5-after-apply.png)"),
        "{body}"
    );
}

#[test]
fn a_ticket_repository_refuses_a_review_with_no_ticket_rather_than_using_pr_n() {
    let desk = Desk::new();
    desk.run(&[
        "repo",
        "pr-assets",
        "--repo",
        "example/larder",
        "--folder",
        "ticket",
    ]);
    let (review, _) = cited(&desk, None);

    let refused = approve(&desk, &review).expect_err("no ticket, so no folder");
    let said = refused.to_string();
    assert!(said.contains("ticket"), "{said}");
    assert!(
        !said.contains("pr-42"),
        "never falls back to pr-<n>: {said}"
    );
}

#[test]
fn the_folder_style_is_pr_until_set_and_only_pr_or_ticket() {
    let desk = Desk::new();
    let shown = desk.json(&["repo", "pr-assets", "--repo", "example/larder"]);
    assert_eq!(shown["pr_assets_folder"], "pr");
    let refused = desk.refused_json(&[
        "repo",
        "pr-assets",
        "--repo",
        "example/larder",
        "--folder",
        "jira",
    ]);
    assert_eq!(refused["error"]["code"], "invalid_value", "{refused}");
}
