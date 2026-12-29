//! `review-desk post`, run as the binary — DEV-1347.
//!
//! **GitHub is faked, and nothing here touches the network.** Each test puts a `gh` of its
//! own first and alone on `PATH`: a shell script that writes what it was sent to a file and
//! answers with a canned review id, or fails, or answers something unreadable. `HOME` is the
//! test's own directory, so Allele is either absent or a listener the test put at
//! `$HOME/.allele/control.sock` — never the developer's real one.

mod common;

use std::path::PathBuf;

use common::Desk;
use review_desk_store::{Actor, DraftStatus, NewDraft, NewReview, PostedTagStatus, ReviewEvent};
use serde_json::Value;
use tempfile::TempDir;

/// A fake `gh`. It records its arguments. A listing of reviews answers from `reviews`; a
/// post records its standard input and answers from `answer`, unless a file called `fail`
/// exists beside it, whose text it prints as `gh`'s error.
///
/// Asked for the pull request itself, it answers from `head` and writes a line to `looks`, not
/// to `calls`. A post or a look waits for as long as `hold-post` or `hold-look` exists.
///
/// Asked whose the pull request is, it answers from `whose`, and from the second question on
/// from `whose-then` if that is there. Without either it fails, as a `gh` with no answer does.
struct FakeGh {
    dir: TempDir,
}

impl FakeGh {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let script = dir.path().join("gh");
        let here = dir.path().display();
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n\
                 hold() {{ n=0; while [ -f \"$1\" ] && [ $n -lt 300 ]; do /bin/sleep 0.1; n=$((n+1)); done; }}\n\
                 case \"$*\" in 'api graphql'*)\n\
                 echo asked >> '{here}/asks'; n=$(/usr/bin/wc -l < '{here}/asks')\n\
                 if [ $n -gt 1 ] && [ -f '{here}/whose-then' ]; then /bin/cat '{here}/whose-then'; exit 0; fi\n\
                 /bin/cat '{here}/whose' || exit 1; exit 0;; esac\n\
                 case \"$*\" in */reviews*) ;; 'api repos/'*/pulls/*)\n\
                 echo \"$@\" >> '{here}/looks'; hold '{here}/hold-look'\n\
                 if [ -f '{here}/look-fails' ]; then /bin/cat '{here}/look-fails' >&2; exit 1; fi\n\
                 /bin/cat '{here}/head' || exit 1; exit 0;; esac\n\
                 echo \"$@\" >> '{here}/calls'\n\
                 case \"$*\" in *--paginate*) /bin/cat '{here}/reviews' 2>/dev/null; exit 0;; esac\n\
                 /bin/cat > '{here}/payload.json'\n\
                 if [ -f '{here}/hang' ]; then n=0; while [ -f '{here}/hang' ] && [ $n -lt 600 ]; do /bin/sleep 0.1; n=$((n+1)); done; exit 1; fi\n\
                 hold '{here}/hold-post'\n\
                 if [ -f '{here}/fail' ]; then /bin/cat '{here}/fail' >&2; exit 1; fi\n\
                 /bin/cat '{here}/answer'\n"
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let gh = FakeGh { dir };
        gh.answer(r#"{"id": 4140231301, "state": "CHANGES_REQUESTED"}"#);
        gh.head(Some("9535132"));
        // Somebody else's, as in every test that does not say otherwise.
        gh.whose(&whose_is(Some(SOMEBODY), PATRICK, false, "9535132"));
        gh
    }

    /// The commit that the pull request is at, or `None` for a `gh` that fails when asked.
    fn head(&self, sha: Option<&str>) {
        let file = self.dir.path().join("head");
        match sha {
            Some(sha) => {
                let answer = serde_json::json!({ "state": "open", "head": { "sha": sha } });
                std::fs::write(file, answer.to_string()).unwrap();
            }
            None => std::fs::remove_file(file).unwrap(),
        }
    }

    /// What GitHub says about whose the pull request is, from now on.
    fn whose(&self, answer: &Value) {
        std::fs::write(self.dir.path().join("whose"), answer.to_string()).unwrap();
    }

    /// GitHub does not answer that question any more.
    fn whose_is_silent(&self) {
        std::fs::remove_file(self.dir.path().join("whose")).unwrap();
    }

    /// What it says from the second question on: the one directly before the send.
    fn whose_then(&self, answer: &Value) {
        std::fs::write(self.dir.path().join("whose-then"), answer.to_string()).unwrap();
    }

    /// How often it was asked whose the pull request is.
    fn asks(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("asks"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    /// How often it was asked for the pull request.
    fn looks(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("looks"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    /// Run `call`, and `then` in the middle of it: once `gh` waits in its `at`, `post` or
    /// `look`.
    fn meanwhile<T>(&self, at: &str, then: impl FnOnce() + Send, call: impl FnOnce() -> T) -> T {
        use std::time::{Duration, Instant};
        let hold = self.dir.path().join(format!("hold-{at}"));
        let begun = self.dir.path().join(match at {
            "post" => "payload.json",
            _ => "looks",
        });
        let _ = std::fs::remove_file(&begun);
        std::fs::write(&hold, "").unwrap();
        std::thread::scope(|both| {
            both.spawn(|| {
                let began = Instant::now();
                while std::fs::read(&begun).unwrap_or_default().is_empty()
                    && began.elapsed() < Duration::from_secs(20)
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                then();
                std::fs::remove_file(&hold).unwrap();
            });
            call()
        })
    }

    fn answer(&self, text: &str) {
        std::fs::write(self.dir.path().join("answer"), text).unwrap();
    }

    /// Make the next post fail with `stderr`, or succeed again with `None`.
    fn fail(&self, stderr: Option<&str>) {
        let flag = self.dir.path().join("fail");
        match stderr {
            Some(stderr) => std::fs::write(flag, stderr).unwrap(),
            None => {
                let _ = std::fs::remove_file(flag);
            }
        }
    }

    /// Make the next post take what it is sent and never answer, until this is switched off.
    fn hang(&self, on: bool) {
        let flag = self.dir.path().join("hang");
        if on {
            std::fs::write(flag, "").unwrap();
        } else {
            let _ = std::fs::remove_file(flag);
        }
    }

    /// The reviews already on the pull request, as `gh api --paginate --jq` prints them.
    fn reviews(&self, reviews: &[(u64, &str)]) {
        let lines: Vec<String> = reviews
            .iter()
            .map(|(id, body)| serde_json::json!({ "id": id, "body": body }).to_string())
            .collect();
        std::fs::write(self.dir.path().join("reviews"), lines.join("\n")).unwrap();
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn payload(&self) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(self.dir.path().join("payload.json")).unwrap(),
        )
        .unwrap()
    }
}

/// A review linked to `session-1`, with an approved draft, and its id.
fn approved(desk: &Desk) -> i64 {
    let store = desk.store();
    let review = store
        .create_review(NewReview {
            repo: "devergehq/locus".to_string(),
            pr: 64,
            head_sha: "9535132".to_string(),
            round: 1,
            session_id: Some("session-1".to_string()),
            ..Default::default()
        })
        .unwrap()
        .id;
    store
        .put_draft(review, NewDraft::ready("The approach fits the ticket."))
        .unwrap();
    let shown = store.draft_shown(review).unwrap();
    store
        .approve_draft(
            review,
            ReviewEvent::RequestChanges,
            Actor::Developer,
            &shown,
        )
        .unwrap();
    review
}

/// `review-desk post` with the fake `gh` alone on `PATH`.
///
/// **With no Allele, no go-ahead line is given**, so the binary never asks any Allele —
/// including the developer's real one, which `post` finds through the passwd entry whatever
/// `HOME` says. With one, the line is given and the `fake-allele` build is pointed at the
/// test's own home.
fn post(desk: &Desk, gh: &FakeGh, review: i64, allele: &Option<PathBuf>) -> assert_cmd::Command {
    let mut command = desk.command();
    command
        .env("PATH", gh.dir.path())
        .env("HOME", desk.dir())
        .args(["post", &review.to_string(), "--session", "session-1"])
        .args(["--go-ahead-at", "1763700000", "--json"]);
    if let Some(home) = allele {
        let line = desk.write_file("go-ahead.txt", "nothing, post it\n");
        command
            .env("REVIEW_DESK_FAKE_ALLELE_HOME", home)
            .arg("--go-ahead-file")
            .arg(line);
    }
    command
}

/// No Allele, and so no go-ahead line.
fn no_allele(_desk: &Desk) -> Option<PathBuf> {
    None
}

/// Make the review's attempt in flight old enough that the next post goes looking for it.
fn age_the_pending_attempt(desk: &Desk, review: i64) {
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute(
            "UPDATE posted_tags SET created_at = created_at - 600 \
             WHERE review_id = ?1 AND status = 'pending'",
            [review],
        )
        .unwrap();
}

fn document(output: &assert_cmd::assert::Assert) -> Value {
    serde_json::from_slice(&output.get_output().stdout).unwrap()
}

#[test]
fn an_approved_review_is_posted_with_its_tag_at_the_reviewed_head() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);

    let done = document(
        &post(&desk, &gh, review, &no_allele(&desk))
            .assert()
            .success(),
    );
    assert_eq!(done["posted"]["status"], "posted");
    assert_eq!(done["posted"]["github_review_id"], "4140231301");
    assert_eq!(
        done["posted"]["basis"], "desk",
        "no go-ahead line, so desk: {done}"
    );

    assert_eq!(
        gh.calls(),
        ["api --method POST repos/devergehq/locus/pulls/64/reviews --input -"]
    );
    let sent = gh.payload();
    assert_eq!(sent["commit_id"], "9535132", "pinned to the reviewed head");
    assert_eq!(sent["event"], "REQUEST_CHANGES");
    let body = sent["body"].as_str().unwrap();
    let tag = done["tag"].as_str().unwrap();
    assert!(
        body.ends_with(tag),
        "the tag is in the body that was sent: {body}"
    );
    assert!(
        tag.starts_with("<!-- review-desk:posted v=1 install="),
        "{tag}"
    );

    let store = desk.store();
    assert_eq!(store.get_draft(review).unwrap().status, DraftStatus::Posted);
    assert_eq!(
        store
            .get_review(review)
            .unwrap()
            .github_review_id
            .as_deref(),
        Some("4140231301")
    );
}

#[test]
fn a_draft_changed_after_approval_is_refused_and_nothing_is_sent() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute(
            "UPDATE draft_sections SET text = 'Something else.' WHERE review_id = ?1",
            [review],
        )
        .unwrap();

    let refused = document(&post(&desk, &gh, review, &no_allele(&desk)).assert().code(1));
    assert_eq!(refused["error"]["code"], "changed_since_shown", "{refused}");
    assert!(gh.calls().is_empty(), "gh was never run");
    assert!(desk.store().posted_tags(review).unwrap().is_empty());
}

#[test]
fn a_failed_call_leaves_the_row_failed_and_may_be_retried() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);

    gh.fail(Some("gh: Validation Failed (HTTP 422)"));
    let broken = document(&post(&desk, &gh, review, &no_allele(&desk)).assert().code(2));
    assert_eq!(broken["error"]["code"], "gh_failed", "{broken}");
    let rows = desk.store().posted_tags(review).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, PostedTagStatus::Failed);
    assert_eq!(rows[0].github_review_id, None);
    assert!(
        rows[0].failure.as_deref().unwrap().contains("422"),
        "{rows:?}"
    );
    assert_eq!(
        desk.store().get_draft(review).unwrap().status,
        DraftStatus::Approved
    );

    gh.fail(None);
    post(&desk, &gh, review, &no_allele(&desk))
        .assert()
        .success();
    let rows = desk.store().posted_tags(review).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].status, PostedTagStatus::Posted);
    assert_eq!(gh.calls().len(), 2);
}

/// **An answer that cannot be read may still be a review that went up**, so the attempt
/// stays pending and the next post is refused without running `gh` at all.
#[test]
fn a_second_post_is_refused_while_the_first_is_pending() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);

    gh.answer("<html>a proxy said something</html>");
    post(&desk, &gh, review, &no_allele(&desk)).assert().code(2);
    assert_eq!(
        desk.store().posted_tags(review).unwrap()[0].status,
        PostedTagStatus::Pending
    );

    gh.answer(r#"{"id": 1}"#);
    let refused = document(&post(&desk, &gh, review, &no_allele(&desk)).assert().code(1));
    assert_eq!(refused["error"]["code"], "post_in_flight", "{refused}");
    assert_eq!(gh.calls().len(), 1, "the second post never reached gh");
}

/// **GitHub created the review and the answer never came back.** A 504 is not a refusal, so
/// the attempt stays pending; the next post finds its tag on the pull request, records it
/// as posted, and sends nothing.
#[test]
fn a_timeout_after_github_created_the_review_is_found_and_not_sent_again() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);

    gh.fail(Some("gh: Gateway Timeout (HTTP 504)"));
    post(&desk, &gh, review, &no_allele(&desk)).assert().code(2);
    let rows = desk.store().posted_tags(review).unwrap();
    assert_eq!(
        rows[0].status,
        PostedTagStatus::Pending,
        "unknown, not failed"
    );

    // It went up anyway: the review on the PR is the body that was sent.
    let sent = gh.payload()["body"].as_str().unwrap().to_string();
    gh.reviews(&[(11, "An earlier review."), (777, &sent)]);
    gh.fail(None);
    age_the_pending_attempt(&desk, review);

    let done = document(
        &post(&desk, &gh, review, &no_allele(&desk))
            .assert()
            .success(),
    );
    assert_eq!(done["reconciled"], true, "{done}");
    assert_eq!(done["posted"]["github_review_id"], "777");
    let calls = gh.calls();
    assert_eq!(
        calls.len(),
        2,
        "one post, one look, no second post: {calls:?}"
    );
    assert!(calls[1].contains("--paginate"), "{calls:?}");
    assert_eq!(
        desk.store().get_draft(review).unwrap().status,
        DraftStatus::Posted
    );
    assert_eq!(desk.store().posted_tags(review).unwrap().len(), 1);
}

/// **And when it did not go up**, the look finds nothing, the attempt is marked failed, and
/// this post goes ahead with a new one.
#[test]
fn a_timeout_that_created_nothing_is_marked_failed_and_posted_afresh() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);

    gh.fail(Some("gh: Bad Gateway (HTTP 502)"));
    post(&desk, &gh, review, &no_allele(&desk)).assert().code(2);
    gh.reviews(&[(11, "An earlier review, by somebody else.")]);
    gh.fail(None);
    age_the_pending_attempt(&desk, review);

    post(&desk, &gh, review, &no_allele(&desk))
        .assert()
        .success();
    let rows = desk.store().posted_tags(review).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].status, PostedTagStatus::Failed);
    assert_eq!(rows[0].github_review_id, None);
    assert_eq!(rows[1].status, PostedTagStatus::Posted);
    assert_eq!(gh.calls().len(), 3, "post, look, post: {:?}", gh.calls());
}

/// **A thread measured on an earlier commit is refused**: pinned to the head, its line
/// could land on the wrong code.
#[test]
fn a_thread_measured_on_an_earlier_commit_is_refused() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = common::open_review(&desk, "acme/portal", "412", "a1b2c3d");
    desk.command()
        .args(["finding", "add", "--review", &review, "--file", "-"])
        .write_stdin(
            r#"{"lens":"error handling","severity":"should","claim":"finding 1",
                "title":"Finding 1","file":"app/Export.php","line":40,"line_sha":"a1b2c3d",
                "flagged_line":40,
                "hunk":{"file":"app/Export.php","start_line":39,
                        "lines":[{"marker":"unchanged","text":"    {"},
                                 {"marker":"added","text":"        return $r;"}]}}"#,
        )
        .assert()
        .success();
    // The author pushes, and the unposted round moves onto the new commit.
    common::open_review(&desk, "acme/portal", "412", "e4f5a6b");
    let sections = desk.write_file(
        "sections.json",
        r#"[{"kind":"prose","text":"**1 Should.**"},
            {"kind":"finding","finding_seq":1,"text":"**in diff** · `Open`"}]"#,
    );
    desk.command()
        .args(["draft", "put", "--review", &review, "--sections"])
        .arg(&sections)
        .assert()
        .success();
    let id: i64 = review.parse().unwrap();
    let store = desk.store();
    store
        .approve_draft(
            id,
            ReviewEvent::RequestChanges,
            Actor::Developer,
            &store.draft_shown(id).unwrap(),
        )
        .unwrap();

    let refused = document(&post(&desk, &gh, id, &no_allele(&desk)).assert().code(1));
    assert_eq!(refused["error"]["code"], "thread_off_head", "{refused}");
    assert!(gh.calls().is_empty(), "nothing was sent");
}

/// **A sign-off given before migration 24 recorded nothing it was of**, so there is nothing
/// to hold the draft to: refused, nothing sent, and no attempt recorded.
#[test]
fn a_sign_off_that_recorded_nothing_it_was_of_is_refused() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    rusqlite::Connection::open(desk.db())
        .unwrap()
        .execute(
            "UPDATE drafts SET approved_body_sha256 = NULL, approved_threads_sha256 = NULL, \
             approved_rev = NULL WHERE review_id = ?1",
            [review],
        )
        .unwrap();
    assert_eq!(desk.store().get_draft(review).unwrap().approved_shown, None);

    let refused = document(&post(&desk, &gh, review, &no_allele(&desk)).assert().code(1));
    assert_eq!(refused["error"]["code"], "draft_status", "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Send it back and approve it again"),
        "{refused}"
    );
    assert!(gh.calls().is_empty(), "nothing was sent");
    assert!(
        desk.store().posted_tags(review).unwrap().is_empty(),
        "no attempt recorded"
    );
}

#[test]
fn a_draft_nobody_approved_is_refused() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let store = desk.store();
    let review = store
        .create_review(NewReview {
            repo: "devergehq/locus".to_string(),
            pr: 64,
            head_sha: "9535132".to_string(),
            round: 1,
            ..Default::default()
        })
        .unwrap()
        .id;
    store
        .put_draft(review, NewDraft::ready("Not signed off."))
        .unwrap();

    let refused = document(&post(&desk, &gh, review, &no_allele(&desk)).assert().code(1));
    assert_eq!(refused["error"]["code"], "draft_status", "{refused}");
    assert!(gh.calls().is_empty());
}

// -- the same, as the tool `review_post` (DEV-2072) ---------------------------------

/// `review-desk mcp` with the fake `gh` alone on `PATH`, and the message that calls the tool.
fn mcp(desk: &Desk, gh: &FakeGh) -> assert_cmd::Command {
    let mut command = desk.command();
    command
        .env("PATH", gh.dir.path())
        .env("HOME", desk.dir())
        .arg("mcp");
    command
}

fn call_of(given: &Value) -> String {
    let params = serde_json::json!({ "name": "review_post", "arguments": given });
    serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params })
        .to_string()
        + "\n"
}

/// Call the tool. What it said, and whether it failed.
fn tool_with(command: &mut assert_cmd::Command, given: &Value) -> (String, bool) {
    let output = command.write_stdin(call_of(given)).assert().success();
    let answer: Value = document(&output);
    let result = &answer["result"];
    (
        result["content"][0]["text"].as_str().unwrap().to_string(),
        result["isError"].as_bool().unwrap(),
    )
}

fn by_tool(desk: &Desk, gh: &FakeGh, review: i64) -> Value {
    let given = serde_json::json!({ "review": review, "session": "session-1" });
    let (said, failed) = tool_with(&mut mcp(desk, gh), &given);
    assert!(!failed, "{said}");
    serde_json::from_str(&said).unwrap()
}

fn tool_refuses(desk: &Desk, gh: &FakeGh, review: i64) -> String {
    let given = serde_json::json!({ "review": review, "session": "session-1" });
    let (said, failed) = tool_with(&mut mcp(desk, gh), &given);
    assert!(failed, "it did it: {said}");
    said
}

#[test]
fn the_tool_posts_what_was_approved_and_says_where_it_is() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    let before = desk.store().get_draft(review).unwrap();

    let done = by_tool(&desk, &gh, review);
    assert_eq!(
        done,
        serde_json::json!({
            "review": review,
            "posted": true,
            "pull_request": "devergehq/locus#64",
            "event": "request_changes",
            "comments": 0,
            "github_review": "4140231301",
            "link": "https://github.com/devergehq/locus/pull/64#pullrequestreview-4140231301",
        })
    );
    assert_eq!(
        gh.calls(),
        ["api --method POST repos/devergehq/locus/pulls/64/reviews --input -"]
    );
    let sent = gh.payload();
    assert_eq!(sent["commit_id"], "9535132");
    assert_eq!(sent["event"], "REQUEST_CHANGES");
    let body = sent["body"].as_str().unwrap();
    assert!(body.starts_with("The approach fits the ticket."), "{body}");
    assert!(body.contains(" basis=desk "), "{body}");

    // The approval is the developer's, as it was, and the record claims no go-ahead.
    let after = desk.store().get_draft(review).unwrap();
    assert_eq!(after.status, DraftStatus::Posted);
    assert_eq!(after.approved_at, before.approved_at);
    assert_eq!(after.approved_by, before.approved_by);
    assert_eq!(after.approved_shown, before.approved_shown);
    let rows = desk.store().posted_tags(review).unwrap();
    assert_eq!(rows[0].session_id, "session-1");
    assert_eq!(rows[0].go_ahead_line, None);
    assert_eq!(rows[0].go_ahead_at, None);

    // Sent twice.
    let said = tool_refuses(&desk, &gh, review);
    assert_eq!(
        said,
        format!("Review {review} is already posted. Nothing was posted again.")
    );
    assert_eq!(gh.calls().len(), 1);
}

/// Nothing an agent says counts as a go-ahead: such an argument is refused as unknown, also
/// for a draft that could be posted.
#[test]
fn the_tool_takes_no_word_for_a_go_ahead() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    for word in ["go_ahead_at", "go_ahead_line", "approved", "basis", "force"] {
        let mut given = serde_json::json!({ "review": review, "session": "session-1" });
        given[word] = serde_json::json!(1763700000);
        let (said, failed) = tool_with(&mut mcp(&desk, &gh), &given);
        assert!(failed, "{said}");
        assert!(
            said.contains(&format!("`{word}` is not an argument")),
            "{said}"
        );
    }
    for given in [
        serde_json::json!({ "review": review }),
        serde_json::json!({ "review": review, "session": " " }),
    ] {
        let (said, failed) = tool_with(&mut mcp(&desk, &gh), &given);
        assert!(failed, "{said}");
    }
    assert!(gh.calls().is_empty());
    assert!(desk.store().posted_tags(review).unwrap().is_empty());
}

/// Every draft that is not approved, or not as it was approved: refused with its own words,
/// `gh` is not run, and no attempt is recorded.
#[test]
fn the_tool_refuses_a_draft_that_is_not_approved_as_it_stands() {
    let gh = FakeGh::new();
    let refuses = |desk: &Desk, review: i64, says: &[&str]| {
        let said = tool_refuses(desk, &gh, review);
        for words in says {
            assert!(said.contains(words), "{words}: {said}");
        }
        assert!(said.contains("Nothing was posted"), "{said}");
        assert!(!said.contains("review-desk "), "a shell command: {said}");
        assert!(gh.calls().is_empty(), "gh was run: {said}");
        assert!(desk.store().posted_tags(review).unwrap().is_empty());
    };

    // Written, and not approved.
    let desk = Desk::new();
    let review: i64 = common::open_review(&desk, "acme/portal", "7", "aaaa111")
        .parse()
        .unwrap();
    refuses(&desk, review, &["has no draft"]);
    let store = desk.store();
    store
        .put_draft(review, NewDraft::ready("Not signed off."))
        .unwrap();
    refuses(&desk, review, &["The user has not approved"]);

    // Sent back, before an approval and after one.
    let shown = store.draft_shown(review).unwrap();
    store.send_back_draft(review, "Shorter.", &shown).unwrap();
    refuses(&desk, review, &["sent the draft", "review_read"]);
    let desk = Desk::new();
    let review = approved(&desk);
    let store = desk.store();
    let shown = store.draft_shown(review).unwrap();
    store.send_back_draft(review, "Wait.", &shown).unwrap();
    refuses(&desk, review, &["sent the draft"]);

    // Taken off by a new commit, and still so when the draft is written again.
    let desk = Desk::new();
    let review = approved(&desk);
    common::open_review(&desk, "devergehq/locus", "64", "e4f5a6b");
    refuses(&desk, review, &["was taken off", "a new commit"]);
    desk.store()
        .put_draft(review, NewDraft::ready("On the new commit."))
        .unwrap();
    refuses(&desk, review, &["was taken off", "approve the draft again"]);

    // Changed under the approval, and an approval that recorded nothing it was of.
    for (change, says) in [
        (
            "UPDATE draft_sections SET text = 'Something else.' WHERE review_id = ?1",
            "is not the one that the user approved",
        ),
        (
            "UPDATE drafts SET approved_body_sha256 = NULL, approved_threads_sha256 = NULL, \
             approved_rev = NULL WHERE review_id = ?1",
            "does not say what was approved",
        ),
    ] {
        let desk = Desk::new();
        let review = approved(&desk);
        rusqlite::Connection::open(desk.db())
            .unwrap()
            .execute(change, [review])
            .unwrap();
        refuses(&desk, review, &[says]);
    }
}

#[test]
fn the_tool_posts_nothing_in_safe_mode() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    let given = serde_json::json!({ "review": review, "session": "session-1" });
    let (said, failed) = tool_with(mcp(&desk, &gh).env("MILLRYTE_SAFE_MODE", "1"), &given);
    assert!(failed);
    assert_eq!(said, "Safe mode: nothing is posted to GitHub.");
    assert!(gh.calls().is_empty());
    assert!(desk.store().posted_tags(review).unwrap().is_empty());
}

/// GitHub certainly refused: it says so, and the same approval posts later.
#[test]
fn the_tool_says_that_a_refused_call_can_be_made_again() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    gh.fail(Some("gh: Validation Failed (HTTP 422)"));
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("was not posted"), "{said}");
    assert!(said.contains("422"), "{said}");
    assert!(said.contains("The approval stands"), "{said}");
    gh.fail(None);
    by_tool(&desk, &gh, review);
}

/// The answer was lost: it says that nobody knows, and the next call is refused.
#[test]
fn the_tool_says_when_it_is_not_known_whether_the_review_is_up() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    gh.fail(Some("gh: Gateway Timeout (HTTP 504)"));
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("It is not known whether"), "{said}");
    assert!(said.contains("Wait two minutes and call again"), "{said}");
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("may be on GitHub"), "{said}");
    assert_eq!(gh.calls().len(), 1);
}

/// A call whose server is ended while `gh` has not answered, which is what an MCP client does
/// that has waited long enough.
fn ended_while_posting(desk: &Desk, gh: &FakeGh, review: i64) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    gh.hang(true);
    let mut server = Command::new(assert_cmd::cargo::cargo_bin("review-desk"))
        .arg("mcp")
        .env("REVIEW_DESK_DB", desk.db())
        .env("PATH", gh.dir.path())
        .env("HOME", desk.dir())
        .env_remove("MILLRYTE_SAFE_MODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let given = serde_json::json!({ "review": review, "session": "session-1" });
    server
        .stdin
        .as_mut()
        .unwrap()
        .write_all(call_of(&given).as_bytes())
        .unwrap();
    let sent = gh.dir.path().join("payload.json");
    let read = || std::fs::read_to_string(&sent).unwrap_or_default();
    let began = Instant::now();
    while serde_json::from_str::<Value>(&read()).is_err() {
        assert!(began.elapsed() < Duration::from_secs(30), "gh got nothing");
        std::thread::sleep(Duration::from_millis(20));
    }
    server.kill().unwrap();
    server.wait().unwrap();
    gh.hang(false);
}

/// **GitHub made the review, and the server was ended before it heard so.** Within two
/// minutes the next call is refused; after them it finds the review and sends nothing.
#[test]
fn a_server_ended_after_github_made_the_review_does_not_post_it_twice() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    ended_while_posting(&desk, &gh, review);
    gh.reviews(&[(778, gh.payload()["body"].as_str().unwrap())]);

    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("Nothing was posted now"), "{said}");
    assert_eq!(gh.calls().len(), 1, "the second call never reached gh");

    age_the_pending_attempt(&desk, review);
    let done = by_tool(&desk, &gh, review);
    assert_eq!(done["was_there_already"], true, "{done}");
    assert_eq!(done["github_review"], "778", "{done}");
    let calls = gh.calls();
    assert_eq!(calls.len(), 2, "one post and one look: {calls:?}");
    assert!(calls[1].contains("--paginate"), "{calls:?}");
}

/// **And when the first call never reached GitHub**, the later one posts, exactly once.
#[test]
fn a_server_ended_before_github_heard_of_it_leads_to_one_post() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    ended_while_posting(&desk, &gh, review);
    gh.reviews(&[(11, "Somebody else's review.")]);

    tool_refuses(&desk, &gh, review);
    assert_eq!(gh.calls().len(), 1);
    age_the_pending_attempt(&desk, review);
    let done = by_tool(&desk, &gh, review);
    assert!(done.get("was_there_already").is_none(), "{done}");
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("already posted"), "{said}");

    let calls = gh.calls();
    assert_eq!(calls.len(), 3, "the lost call, a look, one post: {calls:?}");
    assert!(calls[1].contains("--paginate"), "{calls:?}");
    assert!(calls[2].contains("--method POST"), "{calls:?}");
    let rows = desk.store().posted_tags(review).unwrap();
    let posted = |row: &&review_desk_store::PostedTag| row.status == PostedTagStatus::Posted;
    assert_eq!(rows.iter().filter(posted).count(), 1);
}

// -- an approval that ends while its review is on the way ----------------------------

const ON_GITHUB: &str = "https://github.com/devergehq/locus/pull/64#pullrequestreview-4140231301";

fn send_back(desk: &Desk, review: i64) {
    let store = desk.store();
    let shown = store.draft_shown(review).unwrap();
    store.send_back_draft(review, "Wait.", &shown).unwrap();
}

fn approve_again(desk: &Desk, review: i64, text: &str) -> review_desk_store::Result<()> {
    let store = desk.store();
    store.put_draft(review, NewDraft::ready(text))?;
    let shown = store.draft_shown(review)?;
    let event = ReviewEvent::RequestChanges;
    store.approve_draft(review, event, Actor::Developer, &shown)?;
    Ok(())
}

/// The user takes the approval back when everything is checked and `gh` has not been given the
/// review yet.
#[test]
fn an_approval_taken_back_before_the_send_stops_it() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    let back = || send_back(&desk, review);
    let said = gh.meanwhile("look", back, || tool_refuses(&desk, &gh, review));
    assert!(said.contains("sent the draft"), "{said}");
    assert!(said.contains("Nothing was posted"), "{said}");
    assert!(gh.calls().is_empty(), "it was sent: {:?}", gh.calls());
    let rows = desk.store().posted_tags(review).unwrap();
    assert_eq!(rows[0].status, PostedTagStatus::Failed, "{rows:?}");

    // Not in the way of the next approval.
    approve_again(&desk, review, "Shorter.").unwrap();
    by_tool(&desk, &gh, review);
    assert_eq!(gh.calls().len(), 1);
}

/// The approval in force is of a newer text, and the older one was made ready: the older one is
/// not sent, and the next call posts the newer.
#[test]
fn another_version_approved_before_the_send_stops_the_older_one() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    let anew = || {
        send_back(&desk, review);
        approve_again(&desk, review, "Another text.").unwrap();
    };
    let said = gh.meanwhile("look", anew, || tool_refuses(&desk, &gh, review));
    assert!(said.contains("another version"), "{said}");
    assert!(gh.calls().is_empty(), "it was sent: {:?}", gh.calls());

    by_tool(&desk, &gh, review);
    let sent = gh.payload();
    let body = sent["body"].as_str().unwrap();
    assert!(body.starts_with("Another text."), "{sent}");
}

/// Too late to stop it: the answer says that the review is on GitHub, and so does the record.
/// Nothing else is posted in this round, whatever is approved, and the next one goes on.
#[test]
fn an_approval_taken_back_during_the_send_is_told_as_it_is() {
    for text in ["Another text.", "The approach fits the ticket."] {
        let desk = Desk::new();
        let gh = FakeGh::new();
        let review = approved(&desk);
        let back = || send_back(&desk, review);
        let said = gh.meanwhile("post", back, || tool_refuses(&desk, &gh, review));
        assert!(said.contains(ON_GITHUB), "{said}");
        assert!(said.contains("too late to stop it"), "{said}");
        assert!(!said.contains("Nothing was posted"), "{said}");

        let store = desk.store();
        let rows = store.posted_tags(review).unwrap();
        assert_eq!(rows[0].status, PostedTagStatus::Posted, "{rows:?}");
        assert_eq!(rows[0].github_review_id.as_deref(), Some("4140231301"));
        assert_eq!(
            store.get_draft(review).unwrap().status,
            DraftStatus::SentBack
        );

        // Known, so nothing can be signed off that nobody can post.
        approve_again(&desk, review, text).expect_err("it was signed off");
        assert_eq!(store.get_draft(review).unwrap().posted_at, None);
        assert_eq!(gh.calls().len(), 1);

        // The next commit opens the next round, and that one posts.
        let next: i64 = common::open_review(&desk, "devergehq/locus", "64", "e4f5a6b")
            .parse()
            .unwrap();
        assert_ne!(next, review, "the same round again");
        gh.head(Some("e4f5a6b"));
        gh.answer(r#"{"id": 5}"#);
        approve_again(&desk, next, "Round two.").unwrap();
        by_tool(&desk, &gh, next);
        assert_eq!(gh.calls().len(), 2);
    }
}

/// What the user asked for beside the draft stays on offer for an agent, as it does for a review
/// that was posted in the ordinary way. The draft itself does not.
#[test]
fn a_ticket_asked_for_before_the_send_stays_on_offer() {
    use review_desk_store::{WorkFilter, WorkKind};
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    let store = desk.store();
    store.request_nit_ticket(review, None).unwrap();
    let kinds = || -> Vec<WorkKind> {
        let all = store.work_list(&WorkFilter::default()).unwrap();
        all.into_iter().map(|item| item.kind).collect()
    };
    assert_eq!(kinds(), [WorkKind::DraftApproved]);
    let back = || send_back(&desk, review);
    gh.meanwhile("post", back, || tool_refuses(&desk, &gh, review));
    assert_eq!(kinds(), [WorkKind::NitsToTicket]);
}

/// The same, when nobody heard GitHub's answer: the new draft is already approved when the next
/// call finds the old review. It is not sent, not marked as posted, and not handed out for a
/// post by hand either.
#[test]
fn a_new_draft_is_not_taken_for_the_older_one_on_github() {
    for text in ["Another text.", "The approach fits the ticket."] {
        let desk = Desk::new();
        let gh = FakeGh::new();
        let review = approved(&desk);
        gh.fail(Some("gh: Gateway Timeout (HTTP 504)"));
        tool_refuses(&desk, &gh, review);
        gh.fail(None);
        gh.reviews(&[(4140231301, gh.payload()["body"].as_str().unwrap())]);
        send_back(&desk, review);
        approve_again(&desk, review, text).unwrap();
        age_the_pending_attempt(&desk, review);

        // Twice: the second call knows it from the record.
        for _ in 0..2 {
            let said = tool_refuses(&desk, &gh, review);
            assert!(
                said.contains("It was sent before its approval ended"),
                "{said}"
            );
            assert!(said.contains(ON_GITHUB), "{said}");
            assert!(said.contains("Nothing was posted now"), "{said}");
        }
        let store = desk.store();
        let draft = store.get_draft(review).unwrap();
        assert_eq!(draft.status, DraftStatus::Approved, "marked as posted");
        assert!(store.draft_handover(review).is_err(), "handed out");
        assert!(store.post_draft(review, "99").is_err(), "reported by hand");
        let sends = |call: &&String| call.contains("--method POST");
        assert_eq!(gh.calls().iter().filter(sends).count(), 1);
    }
}

/// With GitHub's number in hand it never says that nothing was posted, also when the record
/// cannot be written.
#[test]
fn a_record_that_cannot_be_written_does_not_hide_the_review() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    let breaks = || {
        rusqlite::Connection::open(desk.db())
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER full BEFORE UPDATE ON posted_tags \
                 BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
            )
            .unwrap();
    };
    let said = gh.meanwhile("post", breaks, || tool_refuses(&desk, &gh, review));
    assert!(said.contains(ON_GITHUB), "{said}");
    assert!(said.contains("could not record"), "{said}");
    assert!(said.contains("not sent twice"), "{said}");
}

/// The reviewer's case for the two above, written without knowing the repair: every call after
/// the send says what is on GitHub, and a text written later is neither sent nor called posted.
#[test]
fn nothing_said_after_the_send_is_untrue() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    let back = || send_back(&desk, review);
    let said = gh.meanwhile("post", back, || tool_refuses(&desk, &gh, review));
    assert!(!said.contains("Nothing was posted"), "{said}");
    assert!(said.contains(ON_GITHUB), "{said}");
    gh.reviews(&[(4140231301, gh.payload()["body"].as_str().unwrap())]);

    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains(ON_GITHUB), "{said}");
    let _ = approve_again(&desk, review, "A NEW TEXT.");
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains(ON_GITHUB), "{said}");
    // Also when GitHub does not say whose the pull request is (DEV-2124).
    gh.whose_is_silent();
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains(ON_GITHUB), "{said}");
    let draft = desk.store().get_draft(review).unwrap();
    assert_ne!(draft.status, DraftStatus::Posted);
    assert!(!gh.payload()["body"]
        .as_str()
        .unwrap()
        .contains("A NEW TEXT"));
    assert_eq!(gh.calls().len(), 1, "{:?}", gh.calls());
}

/// Eight agents at once, also the reviewer's: one of them posts.
#[test]
fn eight_agents_at_once_post_one_review() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    let given = serde_json::json!({ "review": review, "session": "session-1" });
    let posted = std::thread::scope(|all| {
        let calls: Vec<_> = (0..8)
            .map(|_| all.spawn(|| !tool_with(&mut mcp(&desk, &gh), &given).1))
            .collect();
        calls
            .into_iter()
            .map(|call| call.join().unwrap())
            .filter(|did| *did)
            .count()
    });
    assert_eq!(posted, 1);
    assert_eq!(gh.calls().len(), 1, "{:?}", gh.calls());
}

// -- a commit that Review Desk has not heard of ---------------------------------------

/// GitHub is at another commit than the one approved: nothing is sent, and the sign-off is
/// taken off, as the page promises.
#[test]
fn a_newer_commit_on_github_stops_the_post() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    gh.head(Some("e4f5a6b"));
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("was taken off"), "{said}");
    assert!(said.contains("Nothing was posted"), "{said}");
    assert!(gh.calls().is_empty(), "it was sent: {:?}", gh.calls());
    let store = desk.store();
    assert!(store
        .get_draft(review)
        .unwrap()
        .signoff_withdrawn_at
        .is_some());
    assert_eq!(store.get_review(review).unwrap().head_sha, "e4f5a6b");
}

/// No answer, or an empty one, is not a yes. The approval stays, and the next call posts.
#[test]
fn a_commit_that_cannot_be_read_stops_the_post_and_keeps_the_approval() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    for head in [None, Some("")] {
        gh.head(head);
        let said = tool_refuses(&desk, &gh, review);
        assert!(said.contains("did not say whether"), "{said}");
        assert!(said.contains("The approval stands"), "{said}");
        assert!(gh.calls().is_empty(), "it was sent: {:?}", gh.calls());
        gh.head(Some("9535132"));
    }
    assert_eq!(gh.looks(), 2, "once for each call");
    // GitHub writes the commit out in full.
    gh.head(Some("9535132aaaabbbbccccddddeeeeffff000011112"));
    by_tool(&desk, &gh, review);
}

/// A `gh` that is logged out or not there is something only the user can repair, so the answer
/// says that and nothing about a commit.
#[test]
fn a_gh_that_cannot_ask_says_what_is_to_be_repaired() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    let look_fails = gh.dir.path().join("look-fails");
    let logged_out = "To get started with GitHub CLI, please run: gh auth login";
    std::fs::write(&look_fails, logged_out).unwrap();
    let given = serde_json::json!({ "review": review, "session": "session-1" });
    let none = TempDir::new().unwrap();
    for (path, says) in [
        (gh.dir.path(), "gh auth login"),
        (none.path(), "not installed"),
    ] {
        let (said, failed) = tool_with(mcp(&desk, &gh).env("PATH", path), &given);
        assert!(failed, "{said}");
        assert!(said.contains(says), "{said}");
        assert!(said.contains("was not posted"), "{said}");
        assert!(said.contains("call again when that is repaired"), "{said}");
        assert!(!said.contains("new commit"), "{said}");
    }
    assert!(gh.calls().is_empty(), "it was sent: {:?}", gh.calls());

    // GitHub's own trouble is not the user's, and the record keeps what `gh` said.
    std::fs::write(&look_fails, "gh: Bad Gateway (HTTP 502)").unwrap();
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("did not say whether"), "{said}");
    let rows = desk.store().posted_tags(review).unwrap();
    let kept = rows[2].failure.as_deref().unwrap();
    assert!(kept.contains("502"), "{kept}");

    std::fs::remove_file(&look_fails).unwrap();
    by_tool(&desk, &gh, review);
}

/// Time that goes by while GitHub is asked counts for the attempt.
#[test]
fn a_slow_answer_about_the_commit_uses_up_the_time_to_send() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    let review = approved(&desk);
    let a_minute = || {
        rusqlite::Connection::open(desk.db())
            .unwrap()
            .execute("UPDATE posted_tags SET created_at = created_at - 60", [])
            .unwrap();
    };
    let said = gh.meanwhile("look", a_minute, || tool_refuses(&desk, &gh, review));
    assert!(said.contains("was not posted"), "{said}");
    assert!(gh.calls().is_empty(), "it was sent: {:?}", gh.calls());
}

/// A commit that only brought the base branch in keeps the sign-off, so it does not stop the
/// post. Only the newest such commit counts, and only while GitHub is at exactly that one.
#[test]
fn only_the_newest_recorded_base_commit_is_let_through() {
    let only_the_base = |desk: &Desk, sha: &str| {
        desk.command()
            .args(["review", "open", "--repo", "devergehq/locus", "--pr", "64"])
            .args(["--head", sha, "--diff-unchanged"])
            .assert()
            .success();
    };
    for (at, posts) in [("bbbb222", true), ("aaaa111", false), ("cccc333", false)] {
        let desk = Desk::new();
        let gh = FakeGh::new();
        let review = approved(&desk);
        only_the_base(&desk, "aaaa111");
        only_the_base(&desk, "bbbb222");
        gh.head(Some(at));
        if posts {
            by_tool(&desk, &gh, review);
            assert_eq!(gh.payload()["commit_id"], "9535132", "the one approved");
        } else {
            let said = tool_refuses(&desk, &gh, review);
            assert!(said.contains("was taken off"), "{at}: {said}");
            assert!(gh.calls().is_empty(), "{at}: it was sent");
        }
    }
}

/// **Run with `--features fake-allele`**, which CI's `--all-features` does: these stand up an
/// Allele of their own, and only a test build can be pointed at one.
#[cfg(all(unix, feature = "fake-allele"))]
mod allele {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::thread;

    use super::*;

    /// An Allele at `$HOME/.allele/control.sock`, mode 600 as Allele makes it, that answers
    /// one connection with `reply` and hands back what it was asked.
    fn allele(home: &Path, reply: &'static str) -> (PathBuf, thread::JoinHandle<String>) {
        allele_with_mode(home, reply, 0o600)
    }

    fn allele_with_mode(
        home: &Path,
        reply: &'static str,
        mode: u32,
    ) -> (PathBuf, thread::JoinHandle<String>) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(home.join(".allele")).unwrap();
        let path = home.join(".allele").join("control.sock");
        let listener = UnixListener::bind(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut asked = String::new();
            BufReader::new(&stream).read_line(&mut asked).unwrap();
            writeln!(&stream, "{reply}").unwrap();
            asked
        });
        (home.to_path_buf(), handle)
    }

    #[test]
    fn basis_is_typed_only_when_allele_confirms_the_line() {
        let desk = Desk::new();
        let gh = FakeGh::new();
        let review = approved(&desk);
        let sockets = TempDir::new().unwrap();
        let (socket, asked) = allele(
            sockets.path(),
            r#"{"result": "prompt_verified", "typed": true}"#,
        );

        let done = document(&post(&desk, &gh, review, &Some(socket)).assert().success());
        assert_eq!(done["posted"]["basis"], "typed", "{done}");
        assert!(gh.payload()["body"]
            .as_str()
            .unwrap()
            .contains(" basis=typed "));

        assert!(
            !gh.payload()["body"]
                .as_str()
                .unwrap()
                .contains("nothing, post it"),
            "the line itself never posts"
        );
        let asked: Value = serde_json::from_str(&asked.join().unwrap()).unwrap();
        assert_eq!(asked["op"], "prompts_verify");
        assert_eq!(asked["session_id"], "session-1");
        assert_eq!(asked["text"], "nothing, post it");
    }

    /// **Today's Allele has no prompt check**, and answers the op with an error. That is
    /// `desk`, never a guess at `typed`.
    #[test]
    fn an_allele_without_the_check_gives_desk() {
        let desk = Desk::new();
        let gh = FakeGh::new();
        let review = approved(&desk);
        let sockets = TempDir::new().unwrap();
        let (socket, _asked) = allele(
            sockets.path(),
            r#"{"result": "error", "code": "bad_request", "message": "unknown op prompts_verify"}"#,
        );

        let done = document(&post(&desk, &gh, review, &Some(socket)).assert().success());
        assert_eq!(done["posted"]["basis"], "desk", "{done}");
        assert!(
            done["basis_because"]
                .as_str()
                .unwrap()
                .contains("no prompt check"),
            "{done}"
        );
    }

    /// **`HOME` does not choose the Allele.** A socket that would vouch for the line sits
    /// under `HOME`, and the Allele this build is pointed at has none: the answer is `desk`.
    #[test]
    fn an_allele_under_home_is_not_asked() {
        let desk = Desk::new();
        let gh = FakeGh::new();
        let review = approved(&desk);
        let planted = TempDir::new().unwrap();
        let (planted, _asked) = allele(
            planted.path(),
            r#"{"result": "prompt_verified", "typed": true}"#,
        );
        let elsewhere = TempDir::new().unwrap();

        let done = document(
            &post(&desk, &gh, review, &Some(elsewhere.path().to_path_buf()))
                .env("HOME", &planted)
                .assert()
                .success(),
        );
        assert_eq!(done["posted"]["basis"], "desk", "{done}");
    }

    /// **A socket anyone may open is not Allele's**, whatever it answers.
    #[test]
    fn a_socket_that_is_not_the_owners_alone_gives_desk() {
        let desk = Desk::new();
        let gh = FakeGh::new();
        let review = approved(&desk);
        let home = TempDir::new().unwrap();
        let (home, _asked) = allele_with_mode(
            home.path(),
            r#"{"result": "prompt_verified", "typed": true}"#,
            0o666,
        );

        let done = document(&post(&desk, &gh, review, &Some(home)).assert().success());
        assert_eq!(done["posted"]["basis"], "desk", "{done}");
        assert!(
            done["basis_because"].as_str().unwrap().contains("600"),
            "{done}"
        );
    }

    /// An answer that is a yes in any other shape is still not a yes.
    #[test]
    fn an_answer_that_is_not_an_unqualified_yes_gives_desk() {
        let desk = Desk::new();
        let gh = FakeGh::new();
        let review = approved(&desk);
        let sockets = TempDir::new().unwrap();
        let (socket, _asked) = allele(
            sockets.path(),
            r#"{"result": "prompt_verified", "typed": "yes"}"#,
        );

        let done = document(&post(&desk, &gh, review, &Some(socket)).assert().success());
        assert_eq!(done["posted"]["basis"], "desk", "{done}");
    }

    const TOWER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const LAPTOP: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// **From a joined Mac the proof is the same**: Millryte asks the Allele there. What is
    /// typed on a Mac that may not sign off, or on another than the session's, is no go-ahead.
    #[test]
    fn a_post_from_another_mac_is_typed_when_that_mac_may_sign_off() {
        for (from, sign_off, basis) in [
            (LAPTOP, true, "typed"),
            (LAPTOP, false, "desk"),
            (TOWER, true, "desk"),
        ] {
            let desk = Desk::new();
            let gh = FakeGh::new();
            let review = approved(&desk);
            let calling = |mac: &str, sign_off: bool| {
                serde_json::json!({ "format": 1, "mac": mac, "mac_name": "A Mac",
                    "here": mac == TOWER, "session": "session-1", "sign_off": sign_off })
                .to_string()
            };
            desk.command()
                .env("MILLRYTE_CALLER", calling(LAPTOP, false))
                .args(["review", "link", "--review", &review.to_string()])
                .args(["--session", "session-1"])
                .assert()
                .success();

            // Allele's own socket is there too, and nobody asks it.
            let sockets = TempDir::new().unwrap();
            let yes = r#"{"result": "prompt_verified", "typed": true}"#;
            let _own = allele(sockets.path(), r#"{"result": "error", "code": "asked"}"#);
            let folder = sockets.path().join(".millryte");
            std::fs::create_dir_all(&folder).unwrap();
            let listener = UnixListener::bind(folder.join("sessions.sock")).unwrap();
            {
                use std::os::unix::fs::PermissionsExt;
                let owner_only = std::fs::Permissions::from_mode(0o600);
                std::fs::set_permissions(folder.join("sessions.sock"), owner_only).unwrap();
            }
            let (heard, asked) = std::sync::mpsc::channel();
            thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                heard.send(line).unwrap();
                writeln!(&stream, "{yes}").unwrap();
            });

            let mut command = post(&desk, &gh, review, &Some(sockets.path().to_path_buf()));
            command.env("MILLRYTE_CALLER", calling(from, sign_off));
            let done = document(&command.assert().success());
            assert_eq!(done["posted"]["basis"], basis, "{from} {sign_off}: {done}");
            match asked.try_recv() {
                Ok(line) => {
                    assert_eq!(basis, "typed", "nobody needed to be asked");
                    let asked: Value = serde_json::from_str(&line).unwrap();
                    assert_eq!(asked["op"], "prompts_verify");
                    assert_eq!(asked["mac"], LAPTOP);
                    assert_eq!(asked["session_id"], "session-1");
                }
                Err(_) => assert_eq!(basis, "desk"),
            }
        }
    }
}

// -- a review of the user's own pull request (DEV-2124) -----------------------------

const PATRICK: (i64, &str) = (11, "patrick");
const SOMEBODY: (i64, &str) = (22, "somebody");

/// What `gh` prints when asked whose the pull request is.
fn whose_is(
    author: Option<(i64, &str)>,
    account: (i64, &str),
    says_own: bool,
    head: &str,
) -> Value {
    let person = |(id, login): (i64, &str)| serde_json::json!({ "login": login, "databaseId": id });
    serde_json::json!({ "data": {
        "viewer": person(account),
        "repository": { "pullRequest": {
            "headRefOid": head,
            "viewerDidAuthor": says_own,
            "author": author.map(person),
        } },
    } })
}

/// The user's own pull request, at `head`.
fn own_at(head: &str) -> Value {
    whose_is(Some(PATRICK), PATRICK, true, head)
}

fn linted(body: &str, passes: Option<bool>) -> NewDraft {
    NewDraft {
        lint: Some(review_desk_store::DraftLint {
            passes,
            ..Default::default()
        }),
        ..NewDraft::ready(body)
    }
}

/// A review with a draft that is ready, passed the linter, and that nobody signed off.
fn ready(desk: &Desk) -> i64 {
    let review = approved(desk);
    let store = desk.store();
    let shown = store.draft_shown(review).unwrap();
    store.send_back_draft(review, "again", &shown).unwrap();
    store
        .put_draft(review, linted("The approach fits the ticket.", Some(true)))
        .unwrap();
    review
}

fn nothing_went_out(desk: &Desk, gh: &FakeGh, review: i64) {
    assert!(gh.calls().is_empty(), "sent: {:?}", gh.calls());
    let store = desk.store();
    assert_ne!(store.get_draft(review).unwrap().status, DraftStatus::Posted);
    assert!(store
        .posted_tags(review)
        .unwrap()
        .iter()
        .all(|row| row.status == PostedTagStatus::Failed));
}

#[test]
fn a_self_review_goes_out_as_a_comment_and_says_that_nobody_signed_it_off() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = ready(&desk);

    let done = by_tool(&desk, &gh, review);
    assert_eq!(done["posted"], true);
    assert_eq!(done["event"], "comment");
    assert!(done["self_review"].is_string(), "{done}");
    let sent = gh.payload();
    assert_eq!(sent["event"], "COMMENT");
    assert_eq!(sent["commit_id"], "9535132");
    assert!(sent["body"].as_str().unwrap().contains(" basis=self "));
    assert_eq!(gh.asks(), 2, "asked again directly before the send");

    let draft = desk.store().get_draft(review).unwrap();
    assert_eq!(draft.status, DraftStatus::Posted);
    assert!(draft.self_review);
    assert_eq!(draft.event, Some(ReviewEvent::Comment));
    assert_eq!((draft.approved_at, draft.approved_by), (None, None));
    let row = &desk.store().posted_tags(review).unwrap()[0];
    assert_eq!(row.basis, review_desk_store::PostBasis::SelfReview);
    assert!(row.statement.contains("review-desk/self-review@1"));

    // Sent twice.
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("already posted"), "{said}");
    assert_eq!(gh.calls().len(), 1);
}

#[test]
fn the_command_posts_a_self_review_without_a_go_ahead() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = ready(&desk);
    let done = document(
        &desk
            .command()
            .env("PATH", gh.dir.path())
            .env("HOME", desk.dir())
            .args([
                "post",
                &review.to_string(),
                "--session",
                "session-1",
                "--json",
            ])
            .assert()
            .success(),
    );
    assert_eq!(done["posted"]["basis"], "self", "{done}");
}

/// A call that came from another Mac, which may sign off or not.
fn from_a_laptop(sign_off: bool) -> String {
    serde_json::json!({ "format": 1, "mac": "b".repeat(64), "mac_name": "Laptop", "here": false,
        "session": "session-1", "sign_off": sign_off })
    .to_string()
}

/// **A Mac that may not sign off posts what the user signed off and nothing else**, by the
/// command and by the tool. One that may, and one that was never joined, post a self-review.
#[test]
fn a_mac_that_may_not_sign_off_posts_no_self_review_without_a_sign_off() {
    for by_command in [true, false] {
        let desk = Desk::new();
        let gh = FakeGh::new();
        gh.whose(&own_at("9535132"));
        let review = ready(&desk);
        let given = serde_json::json!({ "review": review, "session": "session-1" });

        let refuse = || {
            if by_command {
                let mut command = post(&desk, &gh, review, &no_allele(&desk));
                command.env("MILLRYTE_CALLER", from_a_laptop(false));
                let refused = document(&command.assert().code(1));
                assert_eq!(refused["error"]["code"], "not_signed_off", "{refused}");
            } else {
                let mut command = mcp(&desk, &gh);
                command.env("MILLRYTE_CALLER", from_a_laptop(false));
                let (said, failed) = tool_with(&mut command, &given);
                assert!(failed && said.contains("may not sign off"), "{said}");
                assert!(said.contains("Nothing was posted"), "{said}");
            }
        };
        refuse();
        assert_eq!(gh.asks(), 0, "nobody needed to ask whose it is");
        nothing_went_out(&desk, &gh, review);
        assert!(desk.store().posted_tags(review).unwrap().is_empty());

        // The user signs it off, and then it goes out from there as from anywhere.
        let store = desk.store();
        let shown = store.draft_shown(review).unwrap();
        store
            .approve_draft(review, ReviewEvent::Comment, Actor::Developer, &shown)
            .unwrap();
        let mut command = post(&desk, &gh, review, &no_allele(&desk));
        command.env("MILLRYTE_CALLER", from_a_laptop(false));
        let done = document(&command.assert().success());
        assert_eq!(done["posted"]["basis"], "desk", "{done}");
        assert_eq!(gh.payload()["event"], "COMMENT");
        let draft = desk.store().get_draft(review).unwrap();
        assert_eq!(draft.approved_by, Some(Actor::Developer));
        assert!(!draft.self_review);
    }

    for caller in [None, Some(from_a_laptop(true))] {
        let desk = Desk::new();
        let gh = FakeGh::new();
        gh.whose(&own_at("9535132"));
        let review = ready(&desk);
        let mut command = post(&desk, &gh, review, &no_allele(&desk));
        if let Some(caller) = &caller {
            command.env("MILLRYTE_CALLER", caller);
        }
        let done = document(&command.assert().success());
        assert_eq!(done["posted"]["basis"], "self", "{caller:?}: {done}");
        assert_eq!(gh.asks(), 2, "{caller:?}");
        assert!(desk.store().get_draft(review).unwrap().self_review);
    }
}

/// What is on GitHub already is told before the refusal, which says that nothing was posted.
#[test]
fn a_mac_that_may_not_sign_off_hears_of_an_attempt_without_an_answer() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = ready(&desk);
    gh.fail(Some("gh: HTTP 502: Bad Gateway"));
    post(&desk, &gh, review, &no_allele(&desk))
        .assert()
        .failure();
    let mut command = post(&desk, &gh, review, &no_allele(&desk));
    command.env("MILLRYTE_CALLER", from_a_laptop(false));
    let refused = document(&command.assert().code(1));
    assert_eq!(refused["error"]["code"], "post_in_flight", "{refused}");
    assert_eq!(gh.calls().len(), 1);
}

/// Whatever is not GitHub's plain "this is yours" needs the sign-off.
#[test]
fn any_doubt_about_whose_it_is_needs_the_sign_off() {
    let mut no_id = own_at("9535132");
    no_id["data"]["repository"]["pullRequest"]["author"] =
        serde_json::json!({ "login": "patrick" });
    let zero = (0, "patrick");
    let cases = [
        (
            "somebody else's",
            whose_is(Some(SOMEBODY), PATRICK, false, "9535132"),
        ),
        (
            "gh is another account",
            whose_is(Some(PATRICK), SOMEBODY, false, "9535132"),
        ),
        (
            "the author is gone",
            whose_is(None, PATRICK, true, "9535132"),
        ),
        ("the author has no id", no_id),
        (
            "the ids are empty",
            whose_is(Some(zero), zero, true, "9535132"),
        ),
        (
            "only GitHub's word",
            whose_is(Some(SOMEBODY), PATRICK, true, "9535132"),
        ),
        (
            "only the ids",
            whose_is(Some(PATRICK), PATRICK, false, "9535132"),
        ),
    ];
    for (what, answer) in cases {
        let desk = Desk::new();
        let gh = FakeGh::new();
        gh.whose(&answer);
        let review = ready(&desk);
        let said = tool_refuses(&desk, &gh, review);
        assert!(said.contains("has not approved"), "{what}: {said}");
        nothing_went_out(&desk, &gh, review);
    }

    // No answer, and one that cannot be read.
    for answer in [None, Some(serde_json::json!({ "data": null }))] {
        let desk = Desk::new();
        let gh = FakeGh::new();
        match &answer {
            Some(answer) => gh.whose(answer),
            None => gh.whose_is_silent(),
        }
        let review = ready(&desk);
        let said = tool_refuses(&desk, &gh, review);
        assert!(said.contains("did not say whether"), "{answer:?}: {said}");
        assert!(!said.contains("viewer {"), "the query is in it: {said}");
        nothing_went_out(&desk, &gh, review);
    }
}

#[test]
fn a_self_review_that_is_not_one_any_more_before_the_send_stops() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    gh.whose_then(&whose_is(Some(PATRICK), SOMEBODY, false, "9535132"));
    let review = ready(&desk);
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("no longer says"), "{said}");
    nothing_went_out(&desk, &gh, review);
}

#[test]
fn a_new_commit_stops_a_self_review_until_the_draft_is_written_again() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("aaaaaaa1"));
    let review = ready(&desk);
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("new commit"), "{said}");
    nothing_went_out(&desk, &gh, review);

    // The round has moved to that commit, and the draft is still ready. It is not sent.
    assert_eq!(
        desk.store().get_draft(review).unwrap().status,
        DraftStatus::Ready
    );
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("was written for commit"), "{said}");
    nothing_went_out(&desk, &gh, review);

    desk.store()
        .put_draft(review, linted("Read again.", Some(true)))
        .unwrap();
    assert_eq!(by_tool(&desk, &gh, review)["posted"], true);
}

#[test]
fn a_self_review_needs_the_linter_and_no_private_text() {
    let cases = [
        (linted("Fine.", Some(false)), "did not pass"),
        (linted("Fine.", None), "no result of the review linter"),
        (NewDraft::ready("Fine."), "no result of the review linter"),
        (
            linted("Fine.\nSee /Users/someone/x.rs", Some(true)),
            "line 2 of the review's text has a path on this computer",
        ),
        (
            linted(
                &format!("Fine.\nuse ghp_{}", "someone0".repeat(5)),
                Some(true),
            ),
            "line 2 of the review's text has",
        ),
    ];
    for (draft, says) in cases {
        let desk = Desk::new();
        let gh = FakeGh::new();
        gh.whose(&own_at("9535132"));
        let review = ready(&desk);
        desk.store().put_draft(review, draft).unwrap();
        let said = tool_refuses(&desk, &gh, review);
        assert!(said.contains(says), "{says}: {said}");
        assert!(!said.contains("someone"), "it repeats the text: {said}");
        nothing_went_out(&desk, &gh, review);
    }
}

/// A comment on the code goes out as well as the text, so it is searched as well.
#[test]
fn a_comment_on_the_code_is_searched_for_private_text() {
    let token = format!("ghp_{}", "someone0".repeat(5));
    for (text, stops) in [
        ("See /Users/someone/x.rs", true),
        (token.as_str(), true),
        ("Fine.", false),
    ] {
        let desk = Desk::new();
        let gh = FakeGh::new();
        gh.whose(&own_at("a1b2c3d"));
        let review = common::open_review(&desk, "acme/portal", "412", "a1b2c3d");
        desk.command()
            .args(["finding", "add", "--review", &review, "--file", "-"])
            .write_stdin(
                r#"{"lens":"error handling","severity":"should","claim":"finding 1",
                    "title":"Finding 1","file":"app/Export.php","line":40,"line_sha":"a1b2c3d",
                    "flagged_line":40,"hunk":{"file":"app/Export.php","start_line":39,"lines":[
                    {"marker":"unchanged","text":"    {"},
                    {"marker":"added","text":"        return $r;"}]}}"#,
            )
            .assert()
            .success();
        let review: i64 = review.parse().unwrap();
        let store = desk.store();
        let blocks = vec![
            review_desk_store::NewDraftSection::prose("One finding."),
            review_desk_store::NewDraftSection::finding(1, "Finding 1", text),
        ];
        let draft = NewDraft {
            lint: linted("", Some(true)).lint,
            ..NewDraft::composed(blocks)
        };
        store.put_draft(review, draft).unwrap();
        assert_eq!(store.draft_threads(review).unwrap().len(), 1);

        if !stops {
            by_tool(&desk, &gh, review);
            continue;
        }
        let said = tool_refuses(&desk, &gh, review);
        assert!(said.contains("of the comment on F1 has"), "{said}");
        assert!(!said.contains("someone"), "it repeats the text: {said}");
        nothing_went_out(&desk, &gh, review);
    }
}

/// What an agent hears about a draft that is not ready says nothing about whose it is, because
/// GitHub was not asked.
#[test]
fn a_draft_that_is_not_ready_is_not_called_somebody_elses() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = ready(&desk);
    desk.store()
        .put_draft(review, NewDraft::drafting("Half of it."))
        .unwrap();
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("is not finished"), "{said}");
    assert!(!said.contains("not of their own"), "{said}");
    assert!(said.contains("If it is somebody else's"), "{said}");

    // From a Mac that may not sign off, the user has to approve it whosever it is.
    let given = serde_json::json!({ "review": review, "session": "session-1" });
    let mut command = mcp(&desk, &gh);
    command.env("MILLRYTE_CALLER", from_a_laptop(false));
    let (said, failed) = tool_with(&mut command, &given);
    assert!(failed && said.contains("is not finished"), "{said}");
    assert!(
        said.contains("The user has to approve it after that"),
        "{said}"
    );
    assert!(!said.contains("somebody else's"), "{said}");
    assert_eq!(gh.asks(), 0);

    // Signed off on the own pull request, and a new commit took that off.
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("aaaaaaa1"));
    let review = approved(&desk);
    for _ in 0..2 {
        let said = tool_refuses(&desk, &gh, review);
        assert!(said.contains("was taken off"), "{said}");
        assert!(said.contains("write the draft again"), "{said}");
        assert!(said.contains("If it is somebody else's"), "{said}");
    }
    nothing_went_out(&desk, &gh, review);
}

/// A commit during the send is told as a commit, at once and in every call after it.
#[test]
fn a_commit_during_the_send_of_a_self_review_is_told_as_one() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = ready(&desk);
    let commit = || {
        desk.store()
            .open_review("devergehq/locus", 64, "bbbbbbb2")
            .unwrap();
    };
    let said = gh.meanwhile("post", commit, || tool_refuses(&desk, &gh, review));
    assert!(said.contains("is on GitHub"), "{said}");
    assert!(said.contains("got a new commit"), "{said}");
    assert!(!said.contains("sent back"), "{said}");
    assert!(said.contains("wait for another commit"), "{said}");

    desk.store()
        .put_draft(review, linted("Again.", Some(true)))
        .unwrap();
    gh.whose(&own_at("bbbbbbb2"));
    let said = tool_refuses(&desk, &gh, review);
    assert!(said.contains("its draft or the commit changed"), "{said}");
    assert_eq!(gh.calls().len(), 1, "{:?}", gh.calls());
}

/// Signed off while it is being sent: it is held to that sign-off, and the record and the answer
/// say so. It still goes out as a comment.
#[test]
fn a_self_review_signed_off_during_the_send_keeps_the_sign_off() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = ready(&desk);
    let sign = || {
        let store = desk.store();
        let shown = store.draft_shown(review).unwrap();
        store
            .approve_draft(
                review,
                ReviewEvent::RequestChanges,
                Actor::Developer,
                &shown,
            )
            .unwrap();
    };
    let done = gh.meanwhile("post", sign, || by_tool(&desk, &gh, review));
    assert_eq!(done["event"], "comment", "{done}");
    let said = done["self_review"].as_str().unwrap();
    assert!(said.contains("They approved it"), "{done}");
    let draft = desk.store().get_draft(review).unwrap();
    assert_eq!(draft.status, DraftStatus::Posted);
    assert_eq!(draft.approved_by, Some(Actor::Developer));
    assert!(!draft.self_review);
    assert_eq!(gh.payload()["event"], "COMMENT");
}

#[test]
fn the_command_shows_that_nobody_signed_a_self_review_off() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = ready(&desk);
    by_tool(&desk, &gh, review);
    let shown = desk.run(&["draft", "show", "--review", &review.to_string()]);
    assert!(
        shown.contains("posted as: comment (a self-review, without a sign-off)"),
        "{shown}"
    );
    assert!(!shown.contains("not approved yet"), "{shown}");
}

#[test]
fn a_self_review_is_not_posted_in_safe_mode_or_after_a_send_back() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = ready(&desk);
    let given = serde_json::json!({ "review": review, "session": "session-1" });
    let (said, failed) = tool_with(mcp(&desk, &gh).env("MILLRYTE_SAFE_MODE", "1"), &given);
    assert!(failed, "{said}");
    assert_eq!(gh.asks(), 0);

    send_back(&desk, review);
    tool_refuses(&desk, &gh, review);
    assert_eq!(gh.asks(), 0, "a draft that cannot go out asks nothing");
    nothing_went_out(&desk, &gh, review);
}

/// Signed off as a request for changes or an approval, on the user's own pull request: GitHub
/// takes neither from the author, so it goes out as a comment and keeps the sign-off.
#[test]
fn a_signed_off_draft_on_the_own_pull_request_goes_out_as_a_comment() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = approved(&desk);
    by_tool(&desk, &gh, review);
    assert_eq!(gh.payload()["event"], "COMMENT");
    let draft = desk.store().get_draft(review).unwrap();
    assert_eq!(draft.event, Some(ReviewEvent::Comment));
    assert_eq!(draft.approved_by, Some(Actor::Developer));
    assert!(!draft.self_review);
}

#[test]
fn a_self_review_sent_back_during_the_send_is_told_as_it_is() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = ready(&desk);
    let said = gh.meanwhile(
        "post",
        || send_back(&desk, review),
        || tool_refuses(&desk, &gh, review),
    );
    assert!(said.contains("is on GitHub"), "{said}");
    assert!(said.contains("changed or sent back"), "{said}");
    assert!(!said.contains("approval"), "{said}");
    let store = desk.store();
    assert_eq!(
        store.get_draft(review).unwrap().status,
        DraftStatus::SentBack
    );
    assert!(store.get_review(review).unwrap().github_review_id.is_some());

    // Written again, whatever is wrong with it: the first thing said is what is up.
    for passes in [Some(false), Some(true)] {
        store
            .put_draft(review, linted("A NEW TEXT.", passes))
            .unwrap();
        let said = tool_refuses(&desk, &gh, review);
        assert!(said.contains("is already on GitHub"), "{passes:?}: {said}");
        assert!(!said.contains("approval"), "{passes:?}: {said}");
    }
    assert_eq!(gh.calls().len(), 1, "{:?}", gh.calls());
}

#[test]
fn a_self_review_whose_answer_was_lost_is_found_and_not_sent_again() {
    let desk = Desk::new();
    let gh = FakeGh::new();
    gh.whose(&own_at("9535132"));
    let review = ready(&desk);
    ended_while_posting(&desk, &gh, review);
    let body = gh.payload()["body"].as_str().unwrap().to_string();
    gh.reviews(&[(4_140_231_301, &body)]);
    age_the_pending_attempt(&desk, review);
    let sent = gh
        .calls()
        .iter()
        .filter(|call| call.contains("POST"))
        .count();

    let done = by_tool(&desk, &gh, review);
    assert_eq!(done["was_there_already"], true, "{done}");
    let again = gh
        .calls()
        .iter()
        .filter(|call| call.contains("POST"))
        .count();
    assert_eq!(again, sent);
    assert!(desk.store().get_draft(review).unwrap().self_review);
}
