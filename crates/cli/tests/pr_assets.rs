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
use serde_json::{json, Value};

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
    // The question whose the pull request is (DEV-2124) sends no review.
    let somebody_elses = json!({ "data": {
        "viewer": { "login": "patrick", "databaseId": 11 },
        "repository": { "pullRequest": {
            "headRefOid": HEAD,
            "viewerDidAuthor": false,
            "author": { "login": "somebody", "databaseId": 22 },
        } },
    } });
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ncase \"$*\" in 'api graphql'*) echo '{somebody_elses}'; exit 0;; esac\ncase \"$*\" in */reviews*) ;; 'api repos/'*/pulls/*)\necho '{{\"state\": \"open\", \"head\": {{\"sha\": \"{HEAD}\"}}}}'; exit 0;; esac\n/bin/cat > '{}/payload.json'\necho '{{\"id\": 77, \"state\": \"CHANGES_REQUESTED\"}}'\n",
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

/// `review-desk` with the fake `gh` first on `PATH`, the bare remote, and a name for git.
fn as_reviewer(desk: &Desk, bin: &Path, remote: &Path) -> assert_cmd::Command {
    let mut command = desk.command();
    command
        .env(
            "PATH",
            format!("{}:{}", bin.display(), git_path().display()),
        )
        .env("HOME", desk.dir())
        .env("REVIEW_DESK_PR_ASSETS_REMOTE", remote)
        .env("GIT_AUTHOR_NAME", "Reviewer")
        .env("GIT_AUTHOR_EMAIL", "reviewer@example.test")
        .env("GIT_COMMITTER_NAME", "Reviewer")
        .env("GIT_COMMITTER_EMAIL", "reviewer@example.test");
    command
}

fn post(desk: &Desk, review: &str, bin: &Path, remote: &Path) -> assert_cmd::assert::Assert {
    as_reviewer(desk, bin, remote)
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
 * **The folder is the repository's style**, set once: bakery and lighthouse file their
 * images under the ticket key, Fini under `pr-<n>`. DEV-1555 names
 * `pr-assets/BAKE-41/E-<id>-<slug>.png` for lighthouse.
 */
/// Signed off before or after, a review whose screenshot is not in its run's folder does not go
/// out at all, and says why. The same steps with the run's own picture post it.
#[test]
fn a_review_is_not_posted_when_a_screenshot_leads_out_of_its_run() {
    for (kind, approved_first) in [
        ("its own", true),
        ("a link", true),
        ("a link", false),
        ("a path", true),
        ("a path", false),
    ] {
        let desk = Desk::new();
        let remote = bare(&desk);
        let (review, run) = cited(&desk, None);
        if approved_first {
            approve(&desk, &review).unwrap();
        }
        let private = desk.dir().join("private.png");
        std::fs::write(&private, "private").unwrap();
        let shot = run.join("shots/f1-apply-code-03.png");
        let db = rusqlite::Connection::open(desk.db()).unwrap();
        // The folder that the run was made in, as an earlier version recorded it.
        db.execute("UPDATE evidence_runs SET dir = ?1", [run.to_str().unwrap()])
            .unwrap();
        if kind == "a link" {
            std::fs::remove_file(&shot).unwrap();
            std::os::unix::fs::symlink(&private, &shot).unwrap();
        }
        if kind == "a path" {
            db.execute(
                "UPDATE evidence_runs SET document = replace(document, \
                 'shots/f1-apply-code-03.png', '../private.png')",
                [],
            )
            .unwrap();
        }
        if !approved_first {
            approve(&desk, &review).unwrap();
        }

        let bin = fake_gh(desk.dir());
        let done = post(&desk, &review, &bin, &remote);
        if kind == "its own" {
            done.success();
            assert!(bin.join("payload.json").exists());
            continue;
        }
        let said = done.code(2).get_output().clone();
        let said = [said.stdout, said.stderr].concat();
        let said = String::from_utf8(said).unwrap();
        assert!(
            said.contains("E-5 names a file that is not in its evidence run's folder"),
            "{kind}, {approved_first}: {said}"
        );
        assert!(
            !bin.join("payload.json").exists(),
            "{kind}: GitHub was sent"
        );
        assert_eq!(git(&remote, &["for-each-ref"]), "", "{kind}");

        // Nothing is left of the attempt: with its own picture back, the same draft goes out.
        if kind == "a link" && approved_first {
            std::fs::remove_file(&shot).unwrap();
            std::fs::write(&shot, PNG).unwrap();
            post(&desk, &review, &bin, &remote).success();
            assert!(sent(&bin)["body"].as_str().unwrap().contains(RAW));
        }
    }
}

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
    let (review, _) = cited(&desk, Some("BAKE-41"));
    approve(&desk, &review).unwrap();

    let bin = fake_gh(desk.dir());
    post(&desk, &review, &bin, &remote).success();
    let tree = git(&remote, &["ls-tree", "-r", "--name-only", "pr-assets"]);
    assert_eq!(
        tree.lines().collect::<Vec<_>>(),
        ["BAKE-41/E-5-after-apply.png"]
    );
    let body = sent(&bin)["body"].as_str().unwrap().to_string();
    assert!(
        body.contains("/pr-assets/BAKE-41/E-5-after-apply.png)"),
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
fn the_folder_style_is_pr_until_set_and_only_a_known_one() {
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

/// Tell the store example/larder takes links and not images.
fn takes_links(desk: &Desk) {
    desk.run(&[
        "repo",
        "pr-assets",
        "--repo",
        "example/larder",
        "--folder",
        "link",
    ]);
}

/// Give the run's row a page, or none, whatever the document said.
fn page(desk: &Desk, review: &str, url: Option<&str>) {
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute(
            "UPDATE evidence_runs SET artifact_url = ?2 WHERE review_id = ?1",
            rusqlite::params![review, url],
        )
        .unwrap();
}

#[test]
fn a_repository_that_takes_links_gets_a_link_and_no_commit() {
    let desk = Desk::new();
    let remote = bare(&desk);
    takes_links(&desk);
    let (review, run) = cited(&desk, None);
    page(&desk, &review, Some("https://pages.test/run(1)"));
    // Nothing is copied, so the link stands without this machine's file.
    std::fs::remove_file(run.join("shots/f1-apply-code-03.png")).unwrap();
    approve(&desk, &review).unwrap();

    let bin = fake_gh(desk.dir());
    let done: Value = serde_json::from_slice(
        &post(&desk, &review, &bin, &remote)
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(done["screenshots"]["paths"], serde_json::json!([]));
    assert_eq!(git(&remote, &["for-each-ref"]), "", "nothing is pushed");

    let body = sent(&bin)["body"].as_str().unwrap().to_string();
    assert!(
        body.contains("[E-5 · After Apply](https://pages.test/run%281%29#E-5)"),
        "{body}"
    );
    assert!(body.contains("<sub>E-5 · run 1 at 9803f33</sub>"), "{body}");
    assert!(!body.contains("!["), "no image at all: {body}");
    assert!(!body.contains("raw.githubusercontent.com"), "{body}");
}

#[test]
fn a_run_with_no_page_to_link_is_named_and_not_dropped_in_silence() {
    let desk = Desk::new();
    takes_links(&desk);
    let (review, _) = cited(&desk, None);
    page(&desk, &review, None);

    let shots = desk.store().posted_shots(review.parse().unwrap()).unwrap();
    assert!(!shots[0].attached());
    let why = shots[0].refused.as_deref().unwrap();
    assert!(why.contains("no page to link"), "{why}");
}

#[test]
fn a_link_is_refused_when_its_item_fails_the_secret_check() {
    let desk = Desk::new();
    takes_links(&desk);
    let (review, _) = cited(&desk, None);
    page(&desk, &review, Some("https://pages.test/run"));
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute(
            "UPDATE evidence_runs SET document = replace(document, \
             '\"caption\": \"After Apply\"', \
             '\"caption\": \"After Apply\", \"target\": \"postgres://app:pw@db/x\"') \
             WHERE review_id = ?1",
            [&review],
        )
        .unwrap();

    let shots = desk.store().posted_shots(review.parse().unwrap()).unwrap();
    assert!(shots[0].refused.as_deref().unwrap().contains("target"));
}

#[test]
fn a_draft_signed_off_with_images_is_not_posted_once_the_repository_takes_links() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, _) = signed_off(&desk);
    page(&desk, &review, Some("https://pages.test/run"));
    takes_links(&desk);

    let bin = fake_gh(desk.dir());
    post(&desk, &review, &bin, &remote).code(1);
    assert!(
        !bin.join("payload.json").exists(),
        "GitHub was sent nothing"
    );
    assert_eq!(git(&remote, &["for-each-ref"]), "");
}

#[test]
fn a_style_set_in_another_case_reaches_the_reviews_of_that_repository() {
    let desk = Desk::new();
    desk.run(&[
        "repo",
        "pr-assets",
        "--repo",
        "Example/Larder",
        "--folder",
        "link",
    ]);
    let (review, _) = cited(&desk, None);
    page(&desk, &review, Some("https://pages.test/run"));

    let shots = desk.store().posted_shots(review.parse().unwrap()).unwrap();
    assert_eq!(
        shots[0].page_url.as_deref(),
        Some("https://pages.test/run#E-5")
    );
    let shown = desk.json(&["repo", "pr-assets", "--repo", "EXAMPLE/larder"]);
    assert_eq!(shown["pr_assets_folder"], "link");
}

/// **An upload that takes too long is not followed by the review** (DEV-2082). By then another
/// post may have looked for this one, not found it, and sent the review itself.
#[cfg(unix)]
#[test]
fn a_review_is_not_sent_when_its_screenshots_took_too_long() {
    for by_tool in [false, true] {
        the_upload_takes_a_minute(by_tool);
    }
}

/// A `git` in `bin` that waits at its first call until it may go on: the file that says that it
/// waits, and the one that lets it go on.
#[cfg(unix)]
fn git_that_waits(bin: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;

    let (waits, go) = (bin.join("waits"), bin.join("go"));
    let script = bin.join("git");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n: > '{}'\nn=0\nwhile [ ! -f '{}' ] && [ $n -lt 300 ]; do /bin/sleep 0.1; n=$((n+1)); done\nexec '{}/git' \"$@\"\n",
            waits.display(),
            go.display(),
            git_path().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (waits, go)
}

/// The user takes the approval back while the screenshots are uploaded: the review is not sent
/// (DEV-2072).
#[cfg(unix)]
#[test]
fn an_approval_taken_back_during_the_upload_stops_the_post() {
    use std::time::{Duration, Instant};

    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, _) = signed_off(&desk);
    let bin = fake_gh(desk.dir());
    let (waits, go) = git_that_waits(&bin);
    std::thread::scope(|both| {
        both.spawn(|| {
            let began = Instant::now();
            while !waits.exists() && began.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let store = desk.store();
            let id = review.parse().unwrap();
            let shown = store.draft_shown(id).unwrap();
            let back = store.send_back_draft(id, "Wait.", &shown);
            std::fs::write(&go, "").unwrap();
            back.unwrap();
        });
        let said = post(&desk, &review, &bin, &remote).code(1);
        let said: Value = serde_json::from_slice(&said.get_output().stdout).unwrap();
        assert_eq!(said["error"]["code"], "draft_status", "{said}");
    });
    assert!(!bin.join("payload.json").exists(), "the review was sent");
}

#[cfg(unix)]
fn the_upload_takes_a_minute(by_tool: bool) {
    use std::time::{Duration, Instant};

    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, _) = signed_off(&desk);
    let bin = fake_gh(desk.dir());
    let (waits, go) = git_that_waits(&bin);

    std::thread::scope(|both| {
        both.spawn(|| {
            let began = Instant::now();
            while !waits.exists() && began.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(10));
            }
            // A minute goes by.
            let aged = rusqlite::Connection::open(desk.db()).unwrap().execute(
                "UPDATE posted_tags SET created_at = created_at - 60 WHERE status = 'pending'",
                [],
            );
            std::fs::write(&go, "").unwrap();
            assert_eq!(aged.unwrap(), 1);
        });
        if by_tool {
            let given = serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {
                    "name": "review_post",
                    "arguments": { "review": 1, "session": "session-1" },
                },
            });
            let said = as_reviewer(&desk, &bin, &remote)
                .arg("mcp")
                .write_stdin(format!("{given}\n"))
                .assert()
                .success();
            let said: Value = serde_json::from_slice(&said.get_output().stdout).unwrap();
            assert_eq!(said["result"]["isError"], true, "{said}");
            assert_eq!(
                said["result"]["content"][0]["text"],
                "Review 1 was not posted: uploading the screenshots took too long, so the \
                 review was not sent. The approval stands, so you can call again."
            );
        } else {
            let said = post(&desk, &review, &bin, &remote).code(2);
            let said: Value = serde_json::from_slice(&said.get_output().stdout).unwrap();
            assert_eq!(said["error"]["code"], "post_too_late", "{said}");
        }
    });
    assert!(!bin.join("payload.json").exists(), "the review was sent");

    // The screenshot is up, and the same approval posts.
    post(&desk, &review, &bin, &remote).success();
    assert!(sent(&bin)["body"].as_str().unwrap().contains(RAW));
    let rows = desk.store().posted_tags(review.parse().unwrap()).unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
}

/// A review of the user's own pull request with one screenshot, ready to go out, and a `gh` that
/// says whose it is: `own` at each question in turn, the last one from then on. With a file
/// `refuses` beside it, GitHub answers the review with what that says.
#[cfg(unix)]
fn self_review(desk: &Desk, own: &[bool]) -> (String, PathBuf) {
    let (review, _) = cited(desk, None);
    let blocks = vec![NewDraftSection::finding(
        1,
        "The discount applies twice",
        "Applying SAVE10 twice takes 20% off.",
    )];
    let draft = NewDraft {
        lint: Some(review_desk_store::DraftLint {
            passes: Some(true),
            ..Default::default()
        }),
        ..NewDraft::composed(blocks)
    };
    let id = review.parse().unwrap();
    desk.store().put_draft(id, draft).unwrap();

    let bin = fake_gh(desk.dir());
    let me = json!({ "login": "patrick", "databaseId": 11 });
    let other = json!({ "login": "somebody", "databaseId": 22 });
    for (at, own) in own.iter().enumerate() {
        let answer = json!({ "data": {
            "viewer": me,
            "repository": { "pullRequest": {
                "headRefOid": HEAD,
                "viewerDidAuthor": own,
                "author": if *own { &me } else { &other },
            } },
        } });
        std::fs::write(bin.join(format!("whose-{}", at + 1)), answer.to_string()).unwrap();
    }
    let here = bin.display();
    let last = own.len();
    let first = format!(
        "#!/bin/sh\ncase \"$*\" in 'api graphql'*)\necho asked >> '{here}/asks'\nn=0; while read -r _; do n=$((n+1)); done < '{here}/asks'\n[ $n -gt {last} ] && n={last}\n/bin/cat \"{here}/whose-$n\"; exit 0;; esac\nif [ -f '{here}/refuses' ]; then case \"$*\" in *reviews*) /bin/cat '{here}/refuses' >&2; exit 1;; esac; fi\n"
    );
    let script = std::fs::read_to_string(bin.join("gh")).unwrap();
    std::fs::write(bin.join("gh"), script.replacen("#!/bin/sh\n", &first, 1)).unwrap();
    (review, bin)
}

#[cfg(unix)]
fn post_it(desk: &Desk, review: &str, bin: &Path, remote: &Path) -> assert_cmd::assert::Assert {
    as_reviewer(desk, bin, remote)
        .args(["post", review, "--session", "s", "--json"])
        .assert()
}

/// What `gh` says when GitHub certainly did not take a review.
#[cfg(unix)]
const REFUSED: &str = "gh: Unprocessable Entity (HTTP 422)";

/// Run `script` in the repository at each push, before it is taken.
#[cfg(unix)]
fn at_each_push(remote: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    let hook = remote.join("hooks/pre-receive");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Every file on the branch, or nothing when there is no branch.
#[cfg(unix)]
fn pictures(remote: &Path) -> String {
    match git(remote, &["for-each-ref"]).as_str() {
        "" => String::new(),
        _ => git(remote, &["ls-tree", "-r", "--name-only", "pr-assets"])
            .trim()
            .to_string(),
    }
}

/// The user said that a self-review may take its screenshots along without a sign-off.
#[cfg(unix)]
#[test]
fn a_self_review_takes_its_screenshot_along() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, bin) = self_review(&desk, &[true]);
    post_it(&desk, &review, &bin, &remote).success();
    assert_eq!(sent(&bin)["event"], "COMMENT");
    assert!(sent(&bin).to_string().contains(RAW), "{}", sent(&bin));
    assert!(pictures(&remote).contains(ASSET), "{}", pictures(&remote));
}

/// No picture goes up before the last look at whose the pull request is.
#[cfg(unix)]
#[test]
fn a_self_review_that_is_not_one_any_more_pushes_no_screenshot() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, bin) = self_review(&desk, &[true, false]);
    let said = post_it(&desk, &review, &bin, &remote).failure();
    let said: Value = serde_json::from_slice(&said.get_output().stdout).unwrap();
    assert_eq!(said["error"]["code"], "not_own_any_more", "{said}");
    assert!(!bin.join("payload.json").exists(), "the review was sent");
    assert_eq!(git(&remote, &["for-each-ref"]), "", "a picture was pushed");
}

/// Stopped after the upload, by the look directly before the send or by GitHub: the picture is
/// taken off again, and the next post puts it back.
#[cfg(unix)]
#[test]
fn a_self_review_that_does_not_go_out_leaves_no_screenshot() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, bin) = self_review(&desk, &[true, true, false]);
    post_it(&desk, &review, &bin, &remote).failure();
    assert!(!bin.join("payload.json").exists(), "the review was sent");
    let commits = || git(&remote, &["rev-list", "--count", "pr-assets"]);
    assert_eq!(commits().trim(), "2", "put up and taken off");
    assert_eq!(pictures(&remote), "");

    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, bin) = self_review(&desk, &[true]);
    std::fs::write(bin.join("refuses"), REFUSED).unwrap();
    post_it(&desk, &review, &bin, &remote).failure();
    assert_eq!(pictures(&remote), "");
    std::fs::remove_file(bin.join("refuses")).unwrap();
    post_it(&desk, &review, &bin, &remote).success();
    assert!(pictures(&remote).contains(ASSET), "{}", pictures(&remote));

    // A later round has another picture at the same address. Refused, it leaves the one that the
    // first round shows.
    let shown = format!("pr-assets:{ASSET}");
    let before = git(&remote, &["rev-parse", &shown]);
    let shot = desk.dir().join("run/shots/f1-apply-code-03.png");
    let mut other = std::fs::read(&shot).unwrap();
    other.extend_from_slice(b"another picture");
    std::fs::write(&shot, other).unwrap();
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute_batch(
            "UPDATE reviews SET github_review_id = NULL;
             UPDATE drafts SET status = 'ready', event = NULL, posted_at = NULL, self_review = 0;
             DELETE FROM posted_tags;",
        )
        .unwrap();
    std::fs::write(bin.join("refuses"), REFUSED).unwrap();
    post_it(&desk, &review, &bin, &remote).failure();
    let after = git(&remote, &["rev-parse", &shown]);
    assert_eq!(after, before, "the first round's picture is back");
}

/// GitHub may have taken it, so its picture stays, for the review that may be up.
#[cfg(unix)]
#[test]
fn a_self_review_that_may_be_up_keeps_its_screenshot() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, bin) = self_review(&desk, &[true]);
    std::fs::write(bin.join("refuses"), "gh: Bad Gateway (HTTP 502)").unwrap();
    post_it(&desk, &review, &bin, &remote).failure();
    assert_eq!(pictures(&remote), ASSET);
    let id = review.parse().unwrap();
    assert!(desk.store().pending_post(id).unwrap().is_some());
}

/// The user signed this one off with its picture, so a refusal leaves it for the next try.
#[cfg(unix)]
#[test]
fn a_signed_off_review_that_is_refused_keeps_its_screenshot() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, bin) = self_review(&desk, &[false]);
    approve(&desk, &review).unwrap();
    std::fs::write(bin.join("refuses"), REFUSED).unwrap();
    post_it(&desk, &review, &bin, &remote).failure();
    assert_eq!(pictures(&remote), ASSET);
}

/// While the first agent takes its picture back, its attempt is still open. So a second one
/// cannot post a review that shows the picture and then loses it.
#[cfg(unix)]
#[test]
fn nobody_posts_while_a_screenshot_is_taken_back() {
    use std::time::{Duration, Instant};

    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, bin) = self_review(&desk, &[true]);
    std::fs::write(bin.join("refuses"), REFUSED).unwrap();
    let (waits, go) = (bin.join("push-waits"), bin.join("push-goes-on"));
    // The first push puts the picture up. The second takes it back, and waits.
    let script = format!(
        "[ -f '{up}' ] || {{ : > '{up}'; exit 0; }}\n: > '{}'\nn=0\nwhile [ ! -f '{}' ] && [ $n -lt 200 ]; do /bin/sleep 0.1; n=$((n+1)); done",
        waits.display(),
        go.display(),
        up = bin.join("is-up").display(),
    );
    at_each_push(&remote, &script);
    std::thread::scope(|both| {
        let first = both.spawn(|| post_it(&desk, &review, &bin, &remote).failure());
        let began = Instant::now();
        while !waits.exists() && began.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_file(bin.join("refuses")).unwrap();
        let second = as_reviewer(&desk, &bin, &remote)
            .args(["post", &review, "--session", "s2", "--json"])
            .output();
        std::fs::write(&go, "").unwrap();
        first.join().unwrap();
        let second: Value = serde_json::from_slice(&second.unwrap().stdout).unwrap();
        assert_eq!(second["error"]["code"], "post_in_flight", "{second}");
    });
    assert_eq!(pictures(&remote), "");
    post_it(&desk, &review, &bin, &remote).success();
    assert_eq!(pictures(&remote), ASSET);
}

/// When the picture cannot be taken off again, the answer says that it is still there.
#[cfg(unix)]
#[test]
fn a_screenshot_that_cannot_be_taken_back_is_told() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, bin) = self_review(&desk, &[true]);
    std::fs::write(bin.join("refuses"), REFUSED).unwrap();
    let up = bin.join("is-up");
    let script = format!("[ -f '{0}' ] && exit 1; : > '{0}'", up.display());
    at_each_push(&remote, &script);
    let said = post_it(&desk, &review, &bin, &remote).failure();
    let said: Value = serde_json::from_slice(&said.get_output().stdout).unwrap();
    assert_eq!(said["error"]["code"], "pictures_left", "{said}");
    let message = said["error"]["message"].as_str().unwrap();
    assert!(message.contains("still on the pr-assets branch"), "{said}");
    assert!(!message.contains("were not committed"), "{said}");
    assert_eq!(pictures(&remote), ASSET);
    // The attempt is over all the same, so it can be posted again.
    let id = review.parse().unwrap();
    assert!(desk.store().pending_post(id).unwrap().is_none());
}

/// Somebody has put another picture at the address meanwhile: that one is left alone.
#[cfg(unix)]
#[test]
fn a_screenshot_that_was_changed_meanwhile_is_left_alone() {
    let desk = Desk::new();
    let remote = bare(&desk);
    let (review, bin) = self_review(&desk, &[true]);
    std::fs::write(bin.join("refuses"), REFUSED).unwrap();
    // Between the upload and the answer, in `gh` itself.
    let theirs = desk.dir().join("theirs");
    let change = format!(
        "#!/bin/sh\ncase \"$*\" in *reviews*) PATH='{git}':/bin:/usr/bin; git clone -q -b pr-assets '{remote}' '{theirs}' && echo theirs > '{theirs}/{ASSET}' && git -C '{theirs}' commit -q -a -m theirs && git -C '{theirs}' push -q origin pr-assets;; esac >&2\n",
        git = git_path().display(),
        remote = remote.display(),
        theirs = theirs.display(),
    );
    let script = std::fs::read_to_string(bin.join("gh")).unwrap();
    std::fs::write(bin.join("gh"), script.replacen("#!/bin/sh\n", &change, 1)).unwrap();
    post_it(&desk, &review, &bin, &remote).failure();
    let held = git(&remote, &["show", &format!("pr-assets:{ASSET}")]);
    assert_eq!(held.trim(), "theirs");
}
