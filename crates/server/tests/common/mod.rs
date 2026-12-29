//! What every test here needs: a server on a temporary database, and a client.
//!
//! The client is twenty lines of `TcpStream` rather than an HTTP crate. Every acceptance
//! criterion in DEV-861 is about what something on `127.0.0.1` sees, so the tests speak
//! to a real socket; and a server whose whole argument is dependency weight should not
//! pull a client library in to test itself.

// Every test binary in this directory compiles the whole module, so each one warns about
// whichever helpers it does not happen to use.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use review_desk_harvest::recorded::Recorded;
use review_desk_harvest::{CommitFiles, Comparison, GitHub, PullRequest, ReviewThread, Whose};
use review_desk_server::{Allele, Github, Hostname, Records, Running, Server};
use review_desk_store::{
    BriefBlindPass, BriefDisagreement, BriefFlowBox, BriefOpenChoice, BriefOption,
    BriefOptionVerdict, BriefPart, BriefPartFile, BriefProblem, BriefSupportTable, Disposition,
    DraftLint, DraftStatus, FindingHunk, HunkLine, HunkLineMarker, NewBrief, NewDraft, NewFinding,
    NewOutcome, NewRule, OptionProposer, OutcomeKind, ProblemVerdict, ReviewLayerState, RuleScope,
    RuleStage, Severity, Store, Verification,
};
use serde_json::Value;
use tempfile::TempDir;

/// GitHub responses captured off a real pull request.
///
/// `crates/harvest/tests/fixtures` is used rather than copied. They were captured from
/// `devergehq/locus#64` and they are parsed by `harvest::wire`, which is the same code
/// the live `gh` path goes through — a second copy would be one more thing to keep
/// identical for no gain.
pub fn recorded_github() -> Recorded {
    Recorded::from_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../harvest/tests/fixtures"))
}

/// The head commit `pull_request.json` reports, which is what a resolved review holds.
pub const RECORDED_HEAD_SHA: &str = "46f6ea1645a9bbc9308f791411b2cac1a093367b";

/// The title `pull_request.json` reports, verbatim.
///
/// `devergehq/locus#64`'s own title, as `gh` printed it. Written out here rather than read
/// from the file so that a test asserting the title can be read without opening a fixture
/// — and so that re-capturing the fixture against a different pull request fails loudly
/// instead of silently asserting whatever the new one is called.
pub const RECORDED_TITLE: &str =
    "DEV-795: give dispatcher watchers an exit condition, and a way to see the ones that have none";

/// Additions plus deletions, as `pull_request.json` reports them: 1097 and 3.
pub const RECORDED_CHANGED_LINES: i64 = 1100;

/// Any GitHub reader, with its reads counted.
///
/// This is what makes "refused without a GitHub read" an assertion rather than a hope:
/// the inner reader is one that *would* have answered, so a non-zero count means the
/// handler reached for GitHub before it finished checking the request.
#[derive(Debug)]
pub struct Counted<G> {
    inner: G,
    calls: Arc<AtomicUsize>,
}

/// Wrap a reader, handing back the counter to assert on.
pub fn counted<G: GitHub>(inner: G) -> (Counted<G>, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    (
        Counted {
            inner,
            calls: Arc::clone(&calls),
        },
        calls,
    )
}

impl<G: GitHub> GitHub for Counted<G> {
    fn pull_request(&self, repo: &str, pr: i64) -> review_desk_harvest::Result<PullRequest> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.pull_request(repo, pr)
    }

    fn review_threads(
        &self,
        repo: &str,
        pr: i64,
    ) -> review_desk_harvest::Result<Vec<ReviewThread>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.review_threads(repo, pr)
    }

    fn compare(
        &self,
        repo: &str,
        base: &str,
        head: &str,
    ) -> review_desk_harvest::Result<Comparison> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.compare(repo, base, head)
    }

    fn commit(&self, repo: &str, sha: &str) -> review_desk_harvest::Result<CommitFiles> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.commit(repo, sha)
    }

    fn blob(
        &self,
        repo: &str,
        commit: &str,
        path: &str,
    ) -> review_desk_harvest::Result<review_desk_harvest::BlobAt> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.blob(repo, commit, path)
    }

    fn whose(&self, repo: &str, pr: i64) -> review_desk_harvest::Result<Whose> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.whose(repo, pr)
    }
}

/// A running server, its database, and the directory both die with.
#[derive(Debug)]
pub struct Harness {
    pub running: Running,
    pub store: Store,
    /// The developer cookie, signed in for once at start the way the page does — DEV-1346.
    pub cookie: String,
    _directory: TempDir,
}

/// Start a server on a fresh database, reading GitHub through `github`.
pub fn start(github: impl review_desk_harvest::GitHub + Send + 'static) -> Harness {
    start_on_a_fresh_database(github, None, Allele::none())
}

/// Start a server that also answers to one proxied hostname, as `--hostname` does.
///
/// The name is parsed here rather than passed as a string, so a test cannot name
/// something the command line would have refused.
pub fn start_answering_to(name: &str) -> Harness {
    let proxied = Hostname::parse(name).expect("a hostname the command line would accept");
    start_on_a_fresh_database(Recorded::nothing(), Some(proxied), Allele::none())
}

/// Start a server that asks the Allele socket at `socket` what each review's session is
/// doing, as `review-desk serve` does with `~/.allele/control.sock`.
#[allow(dead_code)]
pub fn start_reading_sessions_from(socket: &std::path::Path) -> Harness {
    start_on_a_fresh_database(Recorded::nothing(), None, Allele::at(socket))
}

/// A stand-in for Allele's control socket: it answers every connection with `reply`, one
/// line, and counts the connections it was asked on.
///
/// The directory is under `/tmp` and short, because a Unix socket's path is limited to
/// about a hundred bytes and a test's default temporary directory can use most of that.
#[allow(dead_code)]
pub fn fake_allele(reply: &'static str) -> (TempDir, std::path::PathBuf, Arc<AtomicUsize>) {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    let directory = tempfile::Builder::new()
        .prefix("rd")
        .tempdir_in("/tmp")
        .expect("a temporary directory");
    let path = directory.path().join("a.sock");
    let listener = UnixListener::bind(&path).expect("binding a socket");
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            counter.fetch_add(1, Ordering::SeqCst);
            let mut reader = BufReader::new(stream.try_clone().expect("cloning a stream"));
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let mut stream = stream;
            let _ = writeln!(stream, "{reply}");
        }
    });
    (directory, path, asked)
}

fn start_on_a_fresh_database(
    github: impl review_desk_harvest::GitHub + Send + 'static,
    proxied: Option<Hostname>,
    allele: Allele,
) -> Harness {
    start_signed_in_or_not(github, proxied, allele, false, |server| server).0
}

/// Start a server that shows the rules this `rulebook` command prints.
#[allow(dead_code)]
pub fn start_reading_rules_from(program: &std::path::Path) -> Harness {
    let rulebook = review_desk_server::Rulebook::at(program);
    start_signed_in_or_not(
        Recorded::nothing(),
        None,
        Allele::none(),
        false,
        move |server| server.reading_rules_from(rulebook),
    )
    .0
}

/// Start a server that hands questions over through the Allele at `socket`, sweeping every
/// `every` and saying what it says to `say` — DEV-1383.
#[allow(dead_code)]
pub fn start_handing_over(
    socket: &std::path::Path,
    every: std::time::Duration,
    say: review_desk_server::Say,
) -> Harness {
    start_signed_in_or_not(
        Recorded::nothing(),
        None,
        Allele::at(socket),
        false,
        move |server| server.sweeping_every(every).saying_to(say),
    )
    .0
}

/// Start a server that `configure` has changed something about.
pub fn start_configured(configure: impl FnOnce(Server) -> Server) -> Harness {
    start_signed_in_or_not(Recorded::nothing(), None, Allele::none(), false, configure).0
}

/// A server that has not been signed in to, and the token that would sign in to it.
///
/// For the tests of signing in itself: every other harness spends its token at start.
pub fn start_holding_its_token() -> (Harness, String) {
    start_signed_in_or_not(Recorded::nothing(), None, Allele::none(), true, |server| {
        server
    })
}

fn start_signed_in_or_not(
    github: impl review_desk_harvest::GitHub + Send + 'static,
    proxied: Option<Hostname>,
    allele: Allele,
    keep_the_token: bool,
    configure: impl FnOnce(Server) -> Server,
) -> (Harness, String) {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("review-desk.db");

    // Two handles on the same file: one the server answers from, one the test seeds and
    // inspects with. That is what lets a test assert a refusal wrote nothing.
    let served = Store::open(&path).expect("opening the served database");
    let store = Store::open(&path).expect("opening the test's handle on the database");

    // Port 0, so tests can run at the same time without choosing ports by hand.
    let server = Server::bind(0, Records::new(served), Github::new(github))
        .expect("binding a free port on 127.0.0.1")
        .also_answering_to(proxied)
        .reading_sessions_from(allele);
    let server = configure(server);

    let token = server
        .sign_in_token()
        .expect("a fresh server holds its token");
    let running = server.spawn();
    let cookie = if keep_the_token {
        String::new()
    } else {
        sign_in(&running.base(), &token)
            .expect("a fresh server's own token buys the developer cookie")
    };

    (
        Harness {
            running,
            store,
            cookie,
            _directory: directory,
        },
        token,
    )
}

/// Trade a sign-in token for the developer cookie, as the page does. `None` when refused.
pub fn sign_in(base: &str, token: &str) -> Option<String> {
    let answer = request(
        base,
        "POST",
        "/api/v1/developer/sign-in",
        Some(&serde_json::json!({ "token": token }).to_string()),
    );
    let set = answer.header("set-cookie")?.to_string();
    set.split(';')
        .next()
        .and_then(|pair| pair.trim().strip_prefix("rd_developer="))
        .map(str::to_string)
}

/// Start a server whose GitHub has nothing recorded, so every read fails.
pub fn start_with_no_github() -> Harness {
    start(Recorded::nothing())
}

impl Harness {
    /// Every row of every table, for a test that nothing was written.
    pub fn everything(&self) -> Vec<String> {
        let conn = rusqlite::Connection::open(self.store.path()).expect("the database");
        let mut tables = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        let names: Vec<String> = tables
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut all = Vec::new();
        for name in names {
            let mut rows = conn.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
            let columns = rows.column_count();
            let mut rows = rows.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let values: Vec<_> = (0..columns).map(|at| row.get_ref(at).unwrap()).collect();
                all.push(format!("{name}: {values:?}"));
            }
        }
        all
    }

    /// A request to the API, under the contract's `/api/v1`.
    pub fn api(&self, method: &str, path: &str, body: Option<&str>) -> Answer {
        self.request(method, &format!("/api/v1{path}"), body)
    }

    /// A request to anything, as the developer's own page would send it.
    ///
    /// **Signed in, and carrying what was shown.** The cookie goes on every request, and a
    /// sign-off that does not say what was shown is given the `shown` the page would send:
    /// the draft's or the brief's, read just before. That is what the page does, so a test
    /// about something else is not made to spell it out; `developer.rs` is where sending
    /// none, or a stale one, is tested, through [`Harness::raw`] and [`Harness::as_anyone`].
    pub fn request(&self, method: &str, path: &str, body: Option<&str>) -> Answer {
        let body = self.with_what_was_shown(method, path, body);
        let address = self
            .running
            .base()
            .trim_start_matches("http://")
            .to_string();
        let cookie = format!("rd_developer={}", self.cookie);
        raw_request(
            &self.running.base(),
            method,
            path,
            &[
                ("Host", &address),
                ("Content-Type", "application/json"),
                ("Cookie", &cookie),
            ],
            body.as_deref(),
        )
    }

    /// An API request with the correct headers and no cookie: anything on this machine
    /// that is not the developer's browser.
    pub fn as_anyone(&self, method: &str, path: &str, body: Option<&str>) -> Answer {
        request(
            &self.running.base(),
            method,
            &format!("/api/v1{path}"),
            body,
        )
    }

    /// What the draft's page would send back as `shown`, read now.
    pub fn draft_shown(&self, review_id: i64) -> Value {
        let path = format!("/api/v1/reviews/{review_id}/draft");
        request_with_cookie(self, "GET", &path, None).json()["shown"].clone()
    }

    /// The `sha256` of the brief, as the review's page was served it, read now.
    pub fn brief_shown(&self, review_id: i64) -> Value {
        let path = format!("/api/v1/reviews/{review_id}");
        request_with_cookie(self, "GET", &path, None).json()["brief"]["sha256"].clone()
    }

    /// `body`, with the `shown` a page would add when this is a sign-off without one.
    fn with_what_was_shown(&self, method: &str, path: &str, body: Option<&str>) -> Option<String> {
        if method != "POST" {
            return body.map(str::to_string);
        }
        let parts: Vec<&str> = path.trim_start_matches("/api/v1/").split('/').collect();
        let (review_id, act) = match parts.as_slice() {
            ["reviews", id, "draft", act] => (id.parse::<i64>().ok(), *act),
            ["reviews", id, "brief", "confirm"] => (id.parse::<i64>().ok(), "confirm"),
            _ => return body.map(str::to_string),
        };
        let Some(review_id) = review_id else {
            return body.map(str::to_string);
        };
        let (field, shown) = match act {
            "approve" | "send-back" | "ticket-and-approve" => {
                ("shown", self.draft_shown(review_id))
            }
            "confirm" => ("shown_brief_sha256", self.brief_shown(review_id)),
            _ => return body.map(str::to_string),
        };
        let mut document: Value = match body {
            None | Some("") => serde_json::json!({}),
            Some(text) => match serde_json::from_str(text) {
                Ok(document) => document,
                // Not JSON: the test is about that, so it goes as it is.
                Err(_) => return Some(text.to_string()),
            },
        };
        match document.as_object_mut() {
            Some(object) if !object.contains_key(field) && !shown.is_null() => {
                object.insert(field.to_string(), shown);
                Some(document.to_string())
            }
            _ => body.map(str::to_string),
        }
    }

    /// A request with the headers stated exactly, and nothing added.
    ///
    /// This is what lets a test be a browser on another origin, or a form post, or a
    /// client that left the `Host` off — none of which the ordinary helper can be,
    /// because it always sends a correct set.
    pub fn raw(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Answer {
        raw_request(&self.running.base(), method, path, headers, body)
    }
}

/// What came back.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    /// The body as JSON. Fails the test if it is not.
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|error| {
            panic!(
                "expected JSON, got {error}: {}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    /// The body as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// One header's value, case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The error code in the contract's error shape.
    ///
    /// The body is the `Error` object itself: every error response in `openapi.yaml` is
    /// `$ref: Error`, and the examples under `contract/examples/errors/` are bare.
    pub fn error_code(&self) -> String {
        self.json()["code"]
            .as_str()
            .unwrap_or_else(|| panic!("no code in {}", self.text()))
            .to_string()
    }
}

/// Make one HTTP/1.1 request and read the whole answer.
///
/// `Connection: close` is sent so the server closes the socket when it has finished,
/// which makes "read to the end" the right way to read the body and keeps the client
/// from having to parse chunked encoding or honour keep-alive.
pub fn request(base: &str, method: &str, path: &str, body: Option<&str>) -> Answer {
    let address = base.trim_start_matches("http://");
    raw_request(
        base,
        method,
        path,
        &[("Host", address), ("Content-Type", "application/json")],
        body,
    )
}

/// One HTTP/1.1 request with exactly these headers, plus the two the transport needs.
///
/// `Connection: close` is always sent so the server closes the socket when it has
/// finished, which makes "read to the end" the right way to read the body; and
/// `Content-Length` is computed, because a test that lies about it is testing the lie.
pub fn raw_request(
    base: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Answer {
    let address = base.trim_start_matches("http://");
    let mut socket = TcpStream::connect(address).expect("connecting to the server");

    let body = body.unwrap_or_default();
    let mut head = format!("{method} {path} HTTP/1.1\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!(
        "Connection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    ));

    if body.len() <= WRITE_BLIND {
        // One write, as before, and no cost: everything the contract sends is small.
        socket
            .write_all(format!("{head}{body}").as_bytes())
            .expect("writing the request");
    } else {
        // **A big body is sent while watching for an answer, and the body-size limit is
        // why.** A server that refuses a request for the length it announced answers from
        // the head alone — which is the entire point of having a limit — and then closes.
        // Writing on past that gets a broken pipe, and the write after *that* earns a
        // reset, which throws away the receive buffer and with it the very answer the test
        // came for. RFC 9110 asks a client sending a large body to watch for an early
        // error response rather than plough on; this one now does.
        //
        // It took a change of transport to notice. The previous one drained a body it had
        // already refused, so writing blind always worked and nobody had to decide whether
        // reading five megabytes in order to discard them was wanted. It is not.
        socket
            .write_all(head.as_bytes())
            .expect("writing the request head");

        if let Some(early) = answered_already(&mut socket) {
            return parse(&early);
        }

        // Not checked: by here the server has had its chance to refuse and did not, but a
        // refusal landing mid-write is still its right rather than this client's business.
        let _ = socket.write_all(body.as_bytes());
    }

    let mut raw = Vec::new();
    socket.read_to_end(&mut raw).expect("reading the answer");
    parse(&raw)
}

/// A body this size or smaller is written in one go, head and all.
///
/// Comfortably over anything the contract sends and comfortably under the server's limit,
/// so the careful path below is taken only by the test that deliberately goes over.
const WRITE_BLIND: usize = 64 * 1024;

/// Whatever the server has already said, if it has said anything.
///
/// Used between the head and a large body. `None` means nothing arrived in the window and
/// the body should be sent; the read timeout is cleared either way, so the caller is
/// handed back a socket that blocks normally.
fn answered_already(socket: &mut TcpStream) -> Option<Vec<u8>> {
    socket
        .set_read_timeout(Some(Duration::from_millis(500)))
        .ok();

    let mut first = [0_u8; 4096];
    let read = socket.read(&mut first);
    socket.set_read_timeout(None).ok();

    match read {
        Ok(got) if got > 0 => {
            let mut raw = first[..got].to_vec();
            let _ = socket.read_to_end(&mut raw);
            Some(raw)
        }
        _ => None,
    }
}

/// Split a raw HTTP answer into a status, headers and a body.
fn parse(raw: &[u8]) -> Answer {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("an answer with a header block");
    let head = String::from_utf8_lossy(&raw[..split]);
    let body = raw[split + 4..].to_vec();

    let mut lines = head.lines();
    let status_line = lines.next().expect("a status line");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status code in {status_line:?}"));

    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .collect();

    Answer {
        status,
        headers,
        body,
    }
}

/// A record with enough in it that every one of the twenty-one operations has something
/// real to answer with.
///
/// Built through the store's public API rather than by writing SQL, so it cannot drift
/// from what the command line would have produced.
#[derive(Debug)]
pub struct Seeded {
    pub review_id: i64,
    /// A second review, on another repository, so cross-repository queries are exercised
    /// by more than one row.
    pub other_review_id: i64,
    pub rule_id: i64,
    pub proposed_rule_id: i64,
    /// A review a session is still working on, for the Inbox's "In progress".
    pub running_review_id: i64,
}

#[allow(clippy::needless_update)]
pub fn seed(store: &Store) -> Seeded {
    let review_id = store
        .open_review("acme/portal", 412, "3f9c2ab")
        .expect("opening a review")
        .review
        .id;

    store
        .set_review_facts(
            review_id,
            &review_desk_store::ReviewFacts {
                title: Some("Retry failed webhook deliveries".to_string()),
                ticket_id: Some("ABC-231".to_string()),
                ticket_url: Some("https://linear.app/acme/issue/ABC-231".to_string()),
                changed_lines: Some(214),
                not_checked: Some(
                    "The admin screens, which this change does not touch.".to_string(),
                ),
            },
        )
        .expect("setting the review's facts");

    for number in 1..=7 {
        let state = match number {
            1 => ReviewLayerState::Done,
            2 => ReviewLayerState::WaitingOnYou,
            3..=5 => ReviewLayerState::Done,
            6 => ReviewLayerState::WaitingOnYou,
            _ => ReviewLayerState::Pending,
        };
        store
            .set_review_layer(review_id, number, state, Some("seeded"))
            .expect("writing a layer");
    }

    store
        .add_finding(
            review_id,
            NewFinding {
                lens: "sibling diff".to_string(),
                severity: Severity::Blocker,
                file: Some("jobs/DeliverWebhook.php".to_string()),
                line: Some(58),
                // The commit that line was counted on, which is this review's head here
                // and is the ordinary case. The second-round test is where it is not.
                line_sha: Some("3f9c2ab".to_string()),
                claim: "A retried delivery is sent without an idempotency key.".to_string(),
                evidence: Some("throwaway test, 2 deliveries for 1 event".to_string()),
                disposition: Disposition::InDraft,
                disposition_reason: None,
                rule_id: None,
                // The first finding carries everything DEV-874 added, including a hunk
                // whose middle line is a removal and whose fourth is blank — so the
                // conformance test validates a filled `FindingHunk` and the awkward text
                // goes over the wire rather than only into the database.
                hunk: Some(FindingHunk {
                    file: "jobs/DeliverWebhook.php".to_string(),
                    start_line: 56,
                    lines: vec![
                        HunkLine {
                            marker: HunkLineMarker::Unchanged,
                            text: "{".to_string(),
                        },
                        HunkLine {
                            marker: HunkLineMarker::Removed,
                            text: "    $client->post($this->endpoint->url);".to_string(),
                        },
                        HunkLine {
                            marker: HunkLineMarker::Added,
                            text: "\t$response = $client->post($this->endpoint->url);  "
                                .to_string(),
                        },
                        HunkLine {
                            marker: HunkLineMarker::Added,
                            text: "   ".to_string(),
                        },
                    ],
                }),
                flagged_line: Some(57),
                inline_comment: Some(
                    "This retry re-sends the payload with no idempotency key.".to_string(),
                ),
                why_it_matters: Some(
                    "A customer whose endpoint answers slowly is charged twice.".to_string(),
                ),
                proof: Some("deliveries for evt_1: 2, expected 1\nnaïve ✓".to_string()),
                proof_note: Some("A throwaway test, not committed.".to_string()),
                verification: Verification::Reproduced,
                suggested_fix: Some("Send the delivery id as the key.".to_string()),
                fix_references: vec!["SendInvoiceEmail.php:44".to_string()],
                ..Default::default()
            },
        )
        .expect("writing a finding");

    store
        .add_finding(
            review_id,
            NewFinding {
                lens: "repetition".to_string(),
                severity: Severity::Nit,
                file: None,
                line: None,
                claim: "Backoff schedule repeated in two files.".to_string(),
                evidence: None,
                disposition: Disposition::HeldBack,
                disposition_reason: Some("a nit; it goes in the ticket".to_string()),
                rule_id: None,
                ..Default::default()
            },
        )
        .expect("writing a second finding");

    // The brief, with every one of the twelve rows the three approved boards draw.
    //
    // **After the findings, which is the order a session writes it in.** A disagreement
    // between the description and the code has to name the finding that raises it, so the
    // change half of a brief cannot be written before the diff has been read.
    //
    // Layer 2 stays `waiting_on_you`: this brief requires confirmation and has not been
    // confirmed, so `put_brief` writes no layer row — which is what `confirmBrief` needs
    // to have something to do.
    let verdict = |problem: i64, verdict: ProblemVerdict, why: &str| BriefOptionVerdict {
        problem,
        verdict,
        why: Some(why.to_string()),
    };
    store
        .put_brief(
            review_id,
            NewBrief {
                problem: "Failed webhook deliveries are never retried.".to_string(),
                diagram: Some("flowchart LR\n  A[Event] --> B[Deliver]".to_string()),
                options: vec![
                    BriefOption {
                        key: "A".to_string(),
                        title: "Retry inside the request".to_string(),
                        argument_for: "Smallest change, no new tables.".to_string(),
                        argument_against: "Holds the request open.".to_string(),
                        chosen: false,
                        proposed_by: OptionProposer::Ticket,
                        verdicts: vec![
                            verdict(
                                1,
                                ProblemVerdict::Partly,
                                "It covers a blip, not an outage.",
                            ),
                            verdict(2, ProblemVerdict::Stays, "Nothing is written down."),
                        ],
                    },
                    BriefOption {
                        key: "B".to_string(),
                        title: "Queue with backoff".to_string(),
                        argument_for: "Meets the 24-hour window.".to_string(),
                        argument_against: "Needs an idempotency key.".to_string(),
                        chosen: true,
                        // The ticket and the blind pass arrived at the same shape, which
                        // is what makes `blind_pass_state` read `ran`.
                        proposed_by: OptionProposer::Both,
                        verdicts: vec![
                            verdict(1, ProblemVerdict::Fixed, "Backoff runs to 24 hours."),
                            verdict(2, ProblemVerdict::Fixed, "A row per attempt is the record."),
                        ],
                    },
                ],
                approach_verdict: Some("B is the right shape for this ticket.".to_string()),
                provenance: Some("from the ticket and the code".to_string()),
                headline: Some(
                    "Deliveries move to a queue, so one that fails is retried.".to_string(),
                ),
                how_it_works_today: Some(
                    "A delivery is sent inside the request that caused it, and a failure \
                     is logged and dropped."
                        .to_string(),
                ),
                flow_before_caption: Some("The delivery is sent inline".to_string()),
                flow_after_caption: Some("The delivery is queued".to_string()),
                flow_before: vec![
                    vec![BriefFlowBox {
                        title: "An event happens".to_string(),
                        note: Some("A subscription changes".to_string()),
                        problem: None,
                    }],
                    // A split row, which is the shape the board draws side by side.
                    vec![
                        BriefFlowBox {
                            title: "The endpoint answers".to_string(),
                            note: Some("Logged and forgotten".to_string()),
                            problem: Some(2),
                        },
                        BriefFlowBox {
                            title: "The endpoint is down".to_string(),
                            note: Some("Nothing retries".to_string()),
                            problem: Some(1),
                        },
                    ],
                ],
                flow_after: vec![vec![BriefFlowBox {
                    title: "A worker sends it".to_string(),
                    note: Some("Retried with backoff".to_string()),
                    problem: Some(1),
                }]],
                problems: vec![
                    BriefProblem {
                        number: 1,
                        label: Some("The inline delivery".to_string()),
                        was_wrong: "A delivery that fails is never tried again.".to_string(),
                        now_fixed: Some("A worker retries it for 24 hours.".to_string()),
                        detail_title: Some("The delivery sent inline".to_string()),
                        detail_before: vec!["The sender waits inside the request.".to_string()],
                        detail_after: vec!["A row is written before anything is sent.".to_string()],
                    },
                    BriefProblem {
                        number: 2,
                        label: Some("No record of an attempt".to_string()),
                        was_wrong: "Nothing records that a delivery was attempted.".to_string(),
                        now_fixed: Some("Every attempt is a row the customer sees.".to_string()),
                        detail_title: Some("No record of an attempt".to_string()),
                        detail_before: vec!["Only a log line nothing reads.".to_string()],
                        detail_after: vec!["One row per attempt, with its status.".to_string()],
                    },
                ],
                support_table: Some(BriefSupportTable {
                    title: Some("The idea: two questions, each with one owner".to_string()),
                    columns: vec![
                        "The question".to_string(),
                        "Who should answer it".to_string(),
                        "Before".to_string(),
                        "After".to_string(),
                    ],
                    rows: vec![vec![
                        "Has this delivery been attempted?".to_string(),
                        "The delivery row".to_string(),
                        "A log line nothing reads".to_string(),
                        "A row with a status".to_string(),
                    ]],
                }),
                blind_pass: Some(BriefBlindPass {
                    given: "A web application delivers events inside the request that \
                            caused them, and a failure is logged and dropped."
                        .to_string(),
                    pick_key: Some("B".to_string()),
                    pick_why: Some("A queued delivery answers both problems.".to_string()),
                    looked_up: "nothing".to_string(),
                    questions: vec!["Must a retry be idempotent?".to_string()],
                }),
                parts: vec![BriefPart {
                    title: "The delivery row and its states".to_string(),
                    summary: "One row per attempt, written before anything is sent.".to_string(),
                    one_line: Some(
                        "A row per attempt, written before anything is sent.".to_string(),
                    ),
                    fixes: vec![1, 2],
                    files: vec![
                        BriefPartFile {
                            path: "jobs/DeliverWebhook.php".to_string(),
                            lines_added: 96,
                            lines_removed: 31,
                            in_diff: true,
                        },
                        // Outside the diff: a file the pull request did not change, which
                        // a part still has to be able to claim.
                        BriefPartFile {
                            path: "app/Support/Backoff.php".to_string(),
                            lines_added: 0,
                            lines_removed: 0,
                            in_diff: false,
                        },
                    ],
                }],
                open_choices: vec![BriefOpenChoice {
                    left_open: "How long a failed delivery is kept".to_string(),
                    chosen: "Thirty days, then the row is pruned".to_string(),
                    why: "The ticket asks for a 24-hour window and stops there.".to_string(),
                    departs_from_ticket: false,
                    finding_seq: Some(1),
                }],
                disagreements: vec![BriefDisagreement {
                    description_says: "A retry carries the first attempt's key.".to_string(),
                    code_does: "The key is generated per attempt.".to_string(),
                    finding_seq: 1,
                }],
                ..Default::default()
            },
        )
        .expect("writing a brief");

    store
        .put_draft(
            review_id,
            NewDraft {
                // **Written in parts**, as a session writes a draft since DEV-877: the
                // summary sentence, a block per finding in the draft, and the not-checked
                // line. The body is what they compose to, and `decideFinding` needs F1's
                // block to be there to decide anything about it.
                body: String::new(),
                sections: Some(vec![
                    review_desk_store::NewDraftSection::prose(
                        "The queue-with-backoff approach fits the ticket.",
                    ),
                    review_desk_store::NewDraftSection::finding(
                        1,
                        "A retried delivery is sent without an idempotency key",
                        "A customer whose endpoint answers slowly is charged twice.",
                    ),
                    review_desk_store::NewDraftSection::prose(
                        "**Not checked:** the admin screens, which this change does not touch.",
                    ),
                ]),
                status: DraftStatus::Ready,
                lint: Some(DraftLint {
                    passes: Some(true),
                    visible_words: Some(118),
                    word_budget: Some(150),
                    findings_in_body: Some(1),
                    findings_expected: Some(1),
                    raised_before_on_pr: Some(0),
                    errors: None,
                    checked_at: Some(review_desk_store::now()),
                }),
            },
        )
        .expect("writing a draft");

    // A developer edit, which is what the Draft preview screen lists.
    store
        .add_outcome(
            review_desk_store::FindingRef { review_id, seq: 2 },
            NewOutcome {
                kind: OutcomeKind::Cut,
                actor: review_desk_store::Actor::Developer,
                detail: Some("rename suggestion".to_string()),
                occurred_at: None,
            },
        )
        .expect("writing a developer outcome");

    let rule_id = store
        .create_rule(NewRule {
            statement: "A retry must carry an idempotency key.".to_string(),
            prevents: "One event delivered twice.".to_string(),
            scope: RuleScope::Repo("acme/portal".to_string()),
            stage: RuleStage::Active,
            origin_review_id: Some(review_id),
            origin_findings: vec![review_desk_store::FindingRef { review_id, seq: 1 }],
            why_proposed: None,
            note: Some("author disagreed once, with a reason you accepted".to_string()),
        })
        .expect("writing a rule")
        .id;

    let proposed_rule_id = store
        .create_rule(NewRule {
            statement: "Do not raise rename-for-clarity suggestions.".to_string(),
            prevents: "Nits that generate more nits.".to_string(),
            scope: RuleScope::Global,
            stage: RuleStage::Proposed,
            origin_review_id: None,
            origin_findings: Vec::new(),
            why_proposed: Some("you cut this from 5 of the last 5 drafts".to_string()),
            note: None,
        })
        .expect("writing a proposed rule")
        .id;

    // A review a session is still working on. In progress means a layer is `running` —
    // a layer waiting on the developer is the other groups' business — so the Inbox's
    // "In progress" group is empty without one of these.
    let running_id = store
        .open_review("acme/billing-api", 93, "bb28cd0")
        .expect("opening a running review")
        .review
        .id;
    store
        .set_review_links(
            running_id,
            review_desk_store::ReviewLinks {
                session_id: Some("allele-ae03f8ce".to_string()),
                ..Default::default()
            },
        )
        .expect("linking the session");
    store
        .set_review_layer(
            running_id,
            5,
            ReviewLayerState::Running,
            Some("code review"),
        )
        .expect("writing a running layer");

    // A second review, on another repository, so the cross-repository queries and the
    // repository list have more than one row to be right about.
    let other_review_id = store
        .open_review("acme/billing-api", 88, "aa17bc9")
        .expect("opening a second review")
        .review
        .id;
    store
        .put_brief(
            other_review_id,
            NewBrief {
                problem: "Invoice totals round per line.".to_string(),
                ..Default::default()
            },
        )
        .expect("writing a second brief");

    Seeded {
        review_id,
        other_review_id,
        rule_id,
        proposed_rule_id,
        running_review_id: running_id,
    }
}

/// What the dashboard would send back as shown for this review's draft — DEV-1346.
///
/// A draft that is not there reads as shown nothing, so a test about refusing it is still
/// refused for the reason it is about.
#[allow(dead_code)]
pub fn shown(store: &review_desk_store::Store, review_id: i64) -> review_desk_store::DraftShown {
    store
        .draft_shown(review_id)
        .unwrap_or_else(|_| review_desk_store::DraftShown {
            body_sha256: String::new(),
            threads_sha256: String::new(),
            draft_rev: 0,
        })
}

/// The hash of this review's brief as the dashboard would send it back, or nothing.
#[allow(dead_code)]
pub fn brief_shown(store: &review_desk_store::Store, review_id: i64) -> String {
    store.brief_sha256(review_id).unwrap_or_default()
}

/// A request with the harness's cookie and nothing else added.
fn request_with_cookie(harness: &Harness, method: &str, path: &str, body: Option<&str>) -> Answer {
    let address = harness
        .running
        .base()
        .trim_start_matches("http://")
        .to_string();
    let cookie = format!("rd_developer={}", harness.cookie);
    raw_request(
        &harness.running.base(),
        method,
        path,
        &[
            ("Host", &address),
            ("Content-Type", "application/json"),
            ("Cookie", &cookie),
        ],
        body,
    )
}

/// Record Locus's synthetic evidence run on a review, as if it had been run at `head_sha`,
/// with its first screenshot on disk. The directory dies with the returned `TempDir`.
///
/// The fixture is the store's own copy of Locus's example; only `run.head_sha` changes, so
/// the run is on the review's head.
pub fn put_evidence(store: &Store, review_id: i64, head_sha: &str) -> TempDir {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../store/tests/fixtures/evidence/synthetic.evidence.json");
    let mut document: Value =
        serde_json::from_str(&std::fs::read_to_string(fixture).expect("the synthetic fixture"))
            .expect("the fixture is JSON");
    document["run"]["head_sha"] = Value::String(head_sha.to_string());
    let directory = TempDir::new().expect("a directory for the run");
    std::fs::create_dir_all(directory.path().join("shots")).expect("shots/");
    std::fs::write(
        directory.path().join("shots/f1-apply-code-01.png"),
        b"\x89PNG\r\n\x1a\nnot really a picture",
    )
    .expect("a screenshot");
    store
        .put_evidence_run(
            review_id,
            &review_desk_store::NewEvidenceRun {
                document: document.to_string(),
                artifact_url: Some("https://claude.ai/artifact/example-evidence-page".to_string()),
                dir: directory.path().to_path_buf(),
            },
        )
        .expect("recording the evidence run");
    directory
}
