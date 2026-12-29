//! GitHub by way of the `gh` command.
//!
//! Review Desk handles no tokens. It runs `gh`, as the Locus linters do, so whatever
//! login the developer already has is the login it uses — and when there is none, the
//! message says so rather than reporting an empty pull request.
//!
//! Every call here is a read except one: [`Gh::post_review`], which `review-desk post`
//! uses to put a review the developer approved on the pull request (DEV-1347). **It is the
//! one GitHub write in Review Desk**, and it goes through the same `gh` login as the reads,
//! so Review Desk still stores no GitHub token of its own.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::{HarvestError, Result};
use crate::github::{BlobAt, CommitFiles, Comparison, GitHub, PullRequest, ReviewThread, Whose};
use crate::wire;

/// A thread's resolved flag exists only in GraphQL; the REST comments endpoint has no
/// such field. 100 is GraphQL's ceiling for one page.
const THREADS_QUERY: &str = "\
query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      reviewThreads(first: 100) {
        nodes {
          isResolved
          resolvedBy { login }
          comments(first: 100) {
            nodes { databaseId author { login } body createdAt originalCommit { oid } }
          }
        }
      }
    }
  }
}";

/// The author, the account that asks and the commit, in one answer (DEV-2124).
const WHOSE_QUERY: &str = "\
query($owner: String!, $name: String!, $number: Int!) {
  viewer { login databaseId }
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      headRefOid
      viewerDidAuthor
      author { login ... on User { databaseId } }
    }
  }
}";

/// How long `gh` may take to say whose a pull request is. A page waits for the answer.
const WHOSE_DEADLINE: Duration = Duration::from_secs(15);

/// One file at one commit, and whether the commit is there at all. DEV-1344.
///
/// `object(expression:)` answers `null` both for a commit GitHub no longer has and for a
/// path the commit does not hold, so the commit is asked for on its own beside it. A blob's
/// `oid` is git's own blob SHA — equal contents, equal id — which is what "did this file
/// change" is answered from. Read per repository rather than from a search, which came
/// back incomplete on 150 of 269 pull requests in the exploration behind this.
const BLOB_QUERY: &str = "\
query($owner: String!, $name: String!, $commit: String!, $file: String!) {
  repository(owner: $owner, name: $name) {
    commit: object(expression: $commit) { oid }
    file: object(expression: $file) { ... on Blob { oid text isBinary isTruncated } }
  }
}";

/// How long the one write may take before `gh` is killed — DEV-1347.
///
/// **A bound the code enforces, not one it assumes of `gh`.** `review-desk post` settles an
/// attempt whose outcome is unknown by looking for it on the pull request, but only once the
/// attempt is older than its own window. That lookup is safe only if no call outlives that
/// window, so the call is killed here, well inside it, and by [`crate::keeper`] when this
/// process is no longer there to do it. A killed call is not a refusal: it may
/// have reached GitHub, and is left for the lookup to settle.
pub const POST_DEADLINE: Duration = Duration::from_secs(60);

/// GitHub, read by running `gh`.
#[derive(Debug, Clone)]
pub struct Gh {
    program: OsString,
    post_deadline: Duration,
}

impl Gh {
    /// `gh`, found on the path.
    pub fn new() -> Self {
        Self {
            program: OsString::from("gh"),
            post_deadline: POST_DEADLINE,
        }
    }

    /// `gh` under another name or at another path.
    pub fn with_program(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            post_deadline: POST_DEADLINE,
        }
    }

    /// The same, with a shorter deadline on the write. For the unit test that proves the
    /// deadline holds; [`POST_DEADLINE`] is what ships, and nothing can lengthen it.
    #[cfg(test)]
    fn with_post_deadline(mut self, deadline: Duration) -> Self {
        self.post_deadline = deadline.min(POST_DEADLINE);
        self
    }

    /// Post a review on a pull request: `POST repos/<repo>/pulls/<pr>/reviews`, with
    /// `payload` as the request body. Returns the id of the review GitHub created.
    ///
    /// **The one write.** The payload is built by the caller from the record — the body
    /// with its tag already at the end, the threads, the event and `commit_id` — and is sent
    /// as it is, on standard input, so nothing in it passes through an argument list.
    ///
    /// Refused in safe mode, here as well as in the command, so that a caller added later
    /// cannot get past it.
    ///
    /// `until`, in seconds since 1970, is when the attempt is over: nothing is sent after it.
    pub fn post_review(&self, repo: &str, pr: i64, payload: &str, until: i64) -> Result<String> {
        if review_desk_store::safe_mode() {
            return Err(HarvestError::SafeMode);
        }
        let answer = self.run_with_input(
            [
                "api",
                "--method",
                "POST",
                &format!("repos/{repo}/pulls/{pr}/reviews"),
                "--input",
                "-",
            ],
            Some(payload.as_bytes()),
            Some((self.post_deadline, until)),
        )?;
        wire::created_review_id(&answer)
    }

    /// Every review on a pull request, as its id and its body — DEV-1347.
    ///
    /// Read by `review-desk post` before it retries an attempt whose outcome was unknown, to
    /// find out whether that attempt's review is already up.
    pub fn review_bodies(&self, repo: &str, pr: i64) -> Result<Vec<(String, String)>> {
        let answer = self.run([
            "api",
            "--paginate",
            &format!("repos/{repo}/pulls/{pr}/reviews"),
            "--jq",
            ".[] | {id: .id, body: .body}",
        ])?;
        answer
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(wire::review_body)
            .collect()
    }

    /// Run `gh` with these arguments and return its standard output.
    fn run<I, S>(&self, args: I) -> Result<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.run_with_input(args, None, None)
    }

    /// Run `gh`, writing `input` to its standard input when there is any, and killing it if
    /// it has not finished by `deadline`.
    fn run_with_input<I, S>(
        &self,
        args: I,
        input: Option<&[u8]>,
        deadline: Option<(Duration, i64)>,
    ) -> Result<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let args: Vec<OsString> = args
            .into_iter()
            .map(|arg| arg.as_ref().to_owned())
            .collect();

        let spawn_error = |error: std::io::Error| match error.kind() {
            // Told apart deliberately: "gh is not installed" and "gh is not logged
            // in" are both exit 2, but a developer fixes them differently.
            std::io::ErrorKind::NotFound => HarvestError::GhMissing,
            _ => HarvestError::GhFailed {
                args: describe(&args),
                status: error.kind().to_string(),
                stderr: error.to_string(),
            },
        };

        let mut command = Command::new(&self.program);
        // A little later than the limit below, which can say what happened.
        #[cfg(unix)]
        if let Some((deadline, until)) = deadline {
            crate::keeper::keep(&mut command, deadline + Duration::from_secs(1), until);
        }
        let mut child = command
            .args(&args)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(spawn_error)?;
        // **Written on a thread of its own**, so a `gh` that never reads its input cannot hold
        // the parent past the deadline below. The pipe closes when the thread ends, which lets
        // `gh` read to EOF. A write that fails is not reported here: `gh` exited early, and its
        // exit status says why.
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            let input = input.to_vec();
            std::thread::spawn(move || {
                let _ = stdin.write_all(&input);
            });
        }
        let output = match deadline {
            None => child.wait_with_output().map_err(spawn_error)?,
            Some((deadline, _)) => {
                // The pipes are drained on threads so a `gh` writing more than a pipe holds
                // cannot stall against a parent that is only polling for its exit.
                let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
                    std::thread::spawn(move || {
                        let mut bytes = Vec::new();
                        if let Some(mut pipe) = pipe {
                            let _ = pipe.read_to_end(&mut bytes);
                        }
                        bytes
                    })
                };
                let stdout = drain(child.stdout.take().map(|pipe| Box::new(pipe) as _));
                let stderr = drain(child.stderr.take().map(|pipe| Box::new(pipe) as _));
                let started = Instant::now();
                let status = loop {
                    if let Some(status) = child.try_wait().map_err(spawn_error)? {
                        break status;
                    }
                    if started.elapsed() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(HarvestError::GhFailed {
                            args: describe(&args),
                            status: "killed".to_string(),
                            stderr: format!(
                                "gh had not answered after {} s and was stopped; the call may \
                                 still have reached GitHub",
                                deadline.as_secs_f32()
                            ),
                        });
                    }
                    std::thread::sleep(Duration::from_millis(50));
                };
                std::process::Output {
                    status,
                    stdout: stdout.join().unwrap_or_default(),
                    stderr: stderr.join().unwrap_or_default(),
                }
            }
        };

        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }

        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if is_logged_out(&stderr) {
            return Err(HarvestError::GhNotAuthenticated);
        }

        Err(HarvestError::GhFailed {
            args: describe(&args),
            status: output
                .status
                .code()
                .map_or_else(|| "killed".to_string(), |code| format!("exit {code}")),
            stderr: stderr.trim().to_string(),
        })
    }
}

impl Default for Gh {
    fn default() -> Self {
        Self::new()
    }
}

impl GitHub for Gh {
    fn pull_request(&self, repo: &str, pr: i64) -> Result<PullRequest> {
        wire::pull_request(&self.run(["api", &format!("repos/{repo}/pulls/{pr}")])?)
    }

    fn review_threads(&self, repo: &str, pr: i64) -> Result<Vec<ReviewThread>> {
        let (owner, name) = split_repo(repo);
        wire::review_threads(&self.run([
            "api",
            "graphql",
            "-f",
            &format!("query={THREADS_QUERY}"),
            "-F",
            &format!("owner={owner}"),
            "-F",
            &format!("name={name}"),
            "-F",
            &format!("number={pr}"),
        ])?)
    }

    fn compare(&self, repo: &str, base: &str, head: &str) -> Result<Comparison> {
        wire::comparison(&self.run(["api", &format!("repos/{repo}/compare/{base}...{head}")])?)
    }

    fn commit(&self, repo: &str, sha: &str) -> Result<CommitFiles> {
        wire::commit(&self.run(["api", &format!("repos/{repo}/commits/{sha}")])?)
    }

    fn blob(&self, repo: &str, commit: &str, path: &str) -> Result<BlobAt> {
        let (owner, name) = split_repo(repo);
        wire::blob(&self.run([
            "api",
            "graphql",
            "-f",
            &format!("query={BLOB_QUERY}"),
            "-F",
            &format!("owner={owner}"),
            "-F",
            &format!("name={name}"),
            // `-f`, not `-F`: these are strings whatever they look like, and `-F` would
            // read an all-digit abbreviated sha as a number.
            "-f",
            &format!("commit={commit}"),
            "-f",
            &format!("file={commit}:{path}"),
        ])?)
    }

    fn whose(&self, repo: &str, pr: i64) -> Result<Whose> {
        let (owner, name) = split_repo(repo);
        let answer = self.run_with_input(
            [
                "api",
                "graphql",
                "-f",
                &format!("query={WHOSE_QUERY}"),
                "-f",
                &format!("owner={owner}"),
                "-f",
                &format!("name={name}"),
                "-F",
                &format!("number={pr}"),
            ],
            None,
            Some((WHOSE_DEADLINE, i64::MAX)),
        );
        // This failure is read by an agent and on the page, so it names the question and leaves
        // the query out.
        wire::whose(&answer.map_err(|error| match error {
            HarvestError::GhFailed { status, stderr, .. } => HarvestError::GhFailed {
                args: format!("api graphql (who opened {repo}#{pr})"),
                status,
                stderr,
            },
            error => error,
        })?)
    }
}

/// `owner/repo` split for GraphQL, which takes the two separately. The store already
/// refuses a repository that is not `owner/repo`, so this needs no second opinion.
fn split_repo(repo: &str) -> (&str, &str) {
    repo.split_once('/').unwrap_or((repo, ""))
}

/// Whether this is `gh` saying nobody is logged in.
fn is_logged_out(stderr: &str) -> bool {
    let stderr = stderr.to_ascii_lowercase();
    stderr.contains("gh auth login")
        || stderr.contains("not logged in")
        || stderr.contains("authentication required")
        || stderr.contains("requires authentication")
}

/// The command, for a message. The arguments carry no secrets — the token lives in
/// `gh`'s own keyring and is never passed through here.
fn describe(args: &[OsString]) -> String {
    args.iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_gh_is_missing_not_broken_in_some_other_way() {
        let gh = Gh::with_program("review-desk-no-such-command");
        let error = gh.pull_request("devergehq/locus", 64).expect_err("no gh");

        assert!(matches!(error, HarvestError::GhMissing));
        assert!(!error.is_refusal(), "an absent gh is exit 2, not exit 1");
        assert_eq!(error.code(), "gh_missing");
    }

    #[test]
    fn ghs_own_words_for_being_logged_out_are_recognised() {
        assert!(is_logged_out(
            "To get started with GitHub CLI, please run: gh auth login"
        ));
        assert!(is_logged_out("error: not logged in to any hosts"));
        assert!(is_logged_out("HTTP 401: Requires authentication"));
        assert!(!is_logged_out("HTTP 404: Not Found"));
    }

    #[test]
    fn a_4xx_is_certainly_not_sent_and_a_5xx_or_a_timeout_may_have_been() {
        let failed = |stderr: &str| HarvestError::GhFailed {
            args: String::new(),
            status: "exit 1".to_string(),
            stderr: stderr.to_string(),
        };
        assert_eq!(
            failed("gh: Validation Failed (HTTP 422)").http_status(),
            Some(422)
        );
        assert_eq!(failed("HTTP 404: Not Found").http_status(), Some(404));
        assert!(failed("gh: Validation Failed (HTTP 422)").certainly_not_sent());
        assert!(!failed("gh: Bad Gateway (HTTP 502)").certainly_not_sent());
        assert!(!failed("HTTP 408: Request Timeout").certainly_not_sent());
        assert!(!failed("Post \"https://api.github.com/...\": i/o timeout").certainly_not_sent());
        assert!(HarvestError::GhNotAuthenticated.certainly_not_sent());
    }

    /// **A write that hangs is stopped at the deadline**, and what it leaves is an outcome
    /// nobody knows — never a refusal that would let a retry go ahead.
    #[cfg(unix)]
    #[test]
    fn a_post_that_hangs_is_killed_at_the_deadline_and_is_not_a_refusal() {
        // **Kept in the repository, never written here** (DEV-1666). Linux will not run a file
        // that any process has open for writing, and a program another test starts at the
        // same moment holds a copy of every file this process has open.
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stand-ins/gh-that-hangs");

        let gh = Gh::with_program(script).with_post_deadline(Duration::from_millis(300));
        let started = Instant::now();
        let error = gh
            .post_review("devergehq/locus", 64, "{}", i64::MAX)
            .expect_err("killed");

        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
        assert!(
            error.to_string().contains("may still have reached GitHub"),
            "{error}"
        );
        assert!(
            !error.certainly_not_sent(),
            "a killed call may have been sent"
        );
    }

    /// Not a test by itself: the program that the next two tests start while its `gh` waits.
    #[cfg(unix)]
    #[test]
    #[ignore = "started by the tests below"]
    fn posts_with_a_gh_that_sends_late() {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/stand-ins/gh-that-sends-late"
        );
        let until = std::env::var("UNTIL").unwrap().parse().unwrap();
        let ms = std::env::var("LIMIT_MS").unwrap().parse().unwrap();
        let _ = Gh::with_program(script)
            .with_post_deadline(Duration::from_millis(ms))
            .post_review("devergehq/locus", 64, "{}", until);
    }

    #[cfg(unix)]
    fn the_program_above(sent: &std::path::Path, limit_ms: &str, until: i64) -> Command {
        let mut program = Command::new(std::env::current_exe().unwrap());
        program
            .args(["--ignored", "--exact"])
            .arg("gh::tests::posts_with_a_gh_that_sends_late")
            .env("SENT", sent)
            .env("LIMIT_MS", limit_ms)
            .env("UNTIL", until.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        program
    }

    /// **A `gh` sends nothing after its time, also when the program that started it was
    /// killed** (DEV-2082). The next attempt would not find the review, post it, and then the
    /// first one would come through as well.
    #[cfg(unix)]
    #[test]
    fn a_gh_whose_program_was_killed_does_not_send_after_its_time() {
        // Killed while `gh` waits. Whether `gh` sent, once it had the time to.
        let sends = |limit_ms: &str, until: i64| {
            let dir = tempfile::tempdir().unwrap();
            let sent = dir.path().join("sent");
            let started = dir.path().join("sent.started");
            let mut program = the_program_above(&sent, limit_ms, until).spawn().unwrap();
            let began = Instant::now();
            while !started.exists() {
                assert!(began.elapsed() < Duration::from_secs(20), "gh never ran");
                std::thread::sleep(Duration::from_millis(10));
            }
            program.kill().unwrap();
            program.wait().unwrap();
            // The stand-in sends 8 s after it started.
            std::thread::sleep(Duration::from_secs(10));
            sent.exists()
        };
        let clock = review_desk_store::now;
        // macOS takes about 3 s to start a script for the first time, so that happens here. The
        // stand-in ends at once without `SENT`.
        let _ = Gh::with_program(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/stand-ins/gh-that-sends-late"
        ))
        .post_review("devergehq/locus", 64, "{}", i64::MAX);
        std::thread::scope(|all| {
            let in_time = all.spawn(|| sends("30000", i64::MAX));
            let too_long = all.spawn(|| sends("4000", i64::MAX));
            let too_late = all.spawn(|| sends("30000", clock() + 5));
            assert!(in_time.join().unwrap(), "the stand-in never sends at all");
            assert!(!too_long.join().unwrap(), "sent after its limit");
            assert!(!too_late.join().unwrap(), "sent after the attempt was over");
        });
    }

    /// **Ctrl-Z stops a program with everything it started**, and must not stop the keeper too:
    /// `gh` would send when the program goes on, long after its time.
    #[cfg(unix)]
    #[test]
    fn a_gh_that_was_stopped_is_ended_at_its_limit() {
        use std::io::Read;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::process::CommandExt;

        let dir = tempfile::tempdir().unwrap();
        let sent = dir.path().join("sent");
        let started = dir.path().join("sent.started");
        let alive = dir.path().join("sent.alive");
        let name = std::ffi::CString::new(alive.as_os_str().as_bytes()).unwrap();
        // Safety: the name is there for the length of the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let mut gh_lives = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&alive)
            .unwrap();

        let mut program = the_program_above(&sent, "2000", i64::MAX)
            .process_group(0)
            .spawn()
            .unwrap();
        let group = program.id() as i32;
        // Safety: a system call on the group that this test started.
        let signal = |signal| unsafe { libc::kill(-group, signal) };
        let wait = |what: &str, done: &mut dyn FnMut() -> bool| {
            let began = Instant::now();
            while !done() {
                if began.elapsed() > Duration::from_secs(20) {
                    signal(libc::SIGKILL);
                    panic!("{what}");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait("gh never ran", &mut || started.exists());
        assert_eq!(signal(libc::SIGSTOP), 0);
        // Nothing to read means that `gh` still has it open, and the end that it is gone.
        wait("gh outlived its limit, stopped", &mut || {
            matches!(gh_lives.read(&mut [0; 1]), Ok(0))
        });
        // The program goes on, as after `fg`, and nothing of it stays behind.
        signal(libc::SIGCONT);
        wait("the program never ended", &mut || {
            program.try_wait().unwrap().is_some()
        });
        wait("something stayed behind", &mut || signal(0) != 0);
        assert!(!sent.exists(), "sent after its limit");
    }

    /// Nothing is even started when the attempt is over, and nobody takes that for a refusal.
    #[cfg(unix)]
    #[test]
    fn a_post_whose_time_is_over_is_not_started() {
        let error = Gh::with_program("/usr/bin/true")
            .post_review("devergehq/locus", 64, "{}", review_desk_store::now())
            .expect_err("too late");
        assert!(!error.certainly_not_sent(), "{error}");
        assert!(error.to_string().contains("timed out"), "{error}");
    }

    #[test]
    fn a_repository_splits_for_graphql() {
        assert_eq!(split_repo("devergehq/locus"), ("devergehq", "locus"));
    }
}
