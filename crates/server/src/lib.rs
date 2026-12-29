//! Review Desk's local HTTP server: the contract's JSON API and the embedded dashboard,
//! from one binary, on the loopback interface.
//!
//! ```no_run
//! use review_desk_harvest::gh::Gh;
//! use review_desk_server::{Records, Server, Github};
//! use review_desk_store::Store;
//!
//! let records = Records::new(Store::open_default()?);
//! let server = Server::bind(7777, records, Github::new(Gh::new()))?;
//! println!("Review Desk is at {}", server.url());
//! server.serve();
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! ## It binds `127.0.0.1` and there is no flag to change that
//!
//! Being able to reach the port is the authorisation for reading, and a change needs the
//! developer's cookie too — `crate::developer`, DEV-1346 — as `contract/README.md` states.
//! **That is sound only while the bind holds** — on `0.0.0.0`, or through a tunnel, the whole
//! record becomes readable by anyone who can reach it. So the address is a constant, not an
//! option: a flag that could widen it is one typo away from publishing the record. The
//! developer's cookie guards changes and not reads, so it is not the authentication that
//! would make a wider bind safe.
//!
//! **Run by the Millryte app the server binds nothing at all.** The app keeps the port and
//! hands over two open listeners, and [`from_app`] refuses one that is not on a loopback
//! address.
//!
//! ## Why `axum`, and why it is not `tiny_http` any more
//!
//! **This used to be `tiny_http`, and the argument for it was a good one that turned out
//! to be wrong.** It read: `rusqlite` is blocking and the store holds one `Connection`, so
//! an async runtime buys this server nothing and costs a thread hop around every handler;
//! `tiny_http` brings four crates of its own against twenty-seven, and the shape it offers
//! — a `Server` that several threads call `recv()` on — is exactly a small fixed worker
//! pool.
//!
//! Every clause of that is still true. What it missed is that a fixed pool of threads, each
//! of which parks on a keep-alive connection for as long as the browser holds it open, can
//! run out — and that the library's own pool did not merely queue when it ran out, it
//! *lost* the connection. A task could be left in its queue with every thread parked on a
//! socket and nothing able to pick it up, so the request on that connection was never
//! answered and never refused. Measured, on the dashboard's first page load: a silent
//! request in about one cold start in five at six connections, which is what Chromium
//! opens per origin. `tests/concurrency.rs` is that fault, written down.
//!
//! It could not be fixed from here. The pool is internal, the crate sets no socket read
//! timeout and exposes no knob for one, and its last release was October 2022. So the
//! choice was to own a fork of an abandoned HTTP server or to use a maintained one.
//!
//! **Twenty-three more crates is the real cost and it is not nothing.** Measured in this
//! workspace rather than guessed: the server's production dependency tree goes from 30
//! crates to 53. Twenty-seven arrive — `axum`, `tokio`, `hyper`, `tower` and what they
//! rest on — and four leave with `tiny_http`: `ascii`, `chunked_transfer` and `log`.
//!
//! What that buys is a
//! transport that does not lose requests, and a concurrency model with no fixed worker
//! count to get wrong: connections are futures on one thread, and the blocking work —
//! every call into the store — is handed to [`tokio::task::spawn_blocking`] at exactly one
//! place. The original argument against an async runtime was about hop cost, and the hop
//! is still there; it is simply worth paying, which a silent hang on first load is not.

#![deny(missing_debug_implementations)]

pub mod allele;
pub mod api;
pub mod assets;
pub mod developer;
pub mod error;
#[cfg(unix)]
pub mod from_app;
pub mod github;
pub mod guard;
pub mod handover;
pub mod hostname;
pub mod link;
pub mod lock;
pub mod route;
pub mod rulebook;
pub mod shared;
pub mod store;
pub mod this_mac;
pub mod wire;

use std::future::IntoFuture;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, FromRequest, Request, State};
use axum::http::{header, HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use axum::serve::ListenerExt;
use axum::Router;
use tokio::runtime::Builder;
use tokio::sync::watch;
use tokio::task::JoinSet;

pub use crate::allele::Allele;
pub use crate::api::{Answered, Api, API_PREFIX};
pub use crate::developer::Developer;
pub use crate::error::{ApiError, Code};
pub use crate::github::Github;
pub use crate::guard::{Address, Names};
pub use crate::handover::{Handover, Say};
pub use crate::hostname::{Hostname, HostnameError};
pub use crate::rulebook::Rulebook;
pub use crate::shared::Shared;
pub use crate::store::Records;
pub use crate::this_mac::ThisMac;

/// The port the contract's `servers` entry names: `http://127.0.0.1:7777/api/v1`.
pub const DEFAULT_PORT: u16 = 7777;

/// The largest request body this server reads.
///
/// A draft body is the biggest thing the contract sends and is a review comment, so this
/// is generous by orders of magnitude. It exists so that a malformed `Content-Length`
/// cannot make the server allocate until the machine gives up.
const MAX_BODY: u64 = 4 * 1024 * 1024;

/// The server could not take the port.
#[derive(Debug, thiserror::Error)]
pub enum BindError {
    /// The port was refused — most often because something else already has it.
    #[error("cannot listen on 127.0.0.1:{port}: {detail}")]
    Listen { port: u16, detail: String },
    /// No sign-in token could be made, because the operating system gave no randomness.
    #[error("cannot make a sign-in token: {detail}")]
    NoToken { detail: String },
}

/// The store and the names this server answers to, as every request sees them.
///
/// The names are carried rather than looked up because the guard checks `Host` against the
/// address actually bound, and with port 0 that is not known until it is.
#[derive(Debug, Clone)]
struct Desk {
    api: Api,
    names: Names,
}

/// A listening server.
///
/// The socket is bound by [`Server::bind`] and the runtime does not exist yet. That
/// ordering is deliberate: [`Server::address`] has to be able to report the port before
/// anything is served, because port 0 means the operating system chooses it and both the
/// tests and `review-desk serve` print it.
#[derive(Debug)]
pub struct Server {
    listeners: Vec<TcpListener>,
    address: SocketAddr,
    api: Api,
    names: Names,
    developer: Developer,
    /// How often the handover thread sweeps, and where it says what it says. DEV-1383.
    sweep_every: Duration,
    say: Say,
}

impl Server {
    /// Take `port` on `127.0.0.1`.
    ///
    /// Port 0 asks the operating system for a free one, which is what the tests use so
    /// that two runs at once cannot collide; [`Server::address`] then reports what was
    /// actually bound.
    pub fn bind(port: u16, records: Records, github: Github) -> Result<Self, BindError> {
        // The only address this server ever binds. Written here, once.
        let wanted = SocketAddr::from((Ipv4Addr::LOCALHOST, port));

        let listener = TcpListener::bind(wanted).map_err(|detail| BindError::Listen {
            port,
            detail: detail.to_string(),
        })?;

        let address = listener.local_addr().unwrap_or(wanted);

        // **Made here, so every server has one and none is handed one by its caller** —
        // except the end-to-end test's, which `developer::e2e_token` reads from the
        // environment only in a debug build made for it.
        let token = match developer::e2e_token() {
            Some(token) => token,
            None => developer::new_secret().map_err(|detail| BindError::NoToken {
                detail: detail.to_string(),
            })?,
        };
        let developer = Developer::signing_in_with(token);

        Ok(Server {
            listeners: vec![listener],
            address,
            api: Api::new(records, github, developer.clone()),
            // Answering to a name is asked for, never assumed.
            names: Names::ByHand {
                bound: address,
                proxied: None,
            },
            developer,
            sweep_every: handover::SWEEP_EVERY,
            say: Say::standard_error(),
        })
    }

    /// Answer on two listeners the Millryte app opened, at the address it gave.
    ///
    /// No sign-in token is made: the app asks for a link each time one is wanted.
    #[cfg(unix)]
    pub(crate) fn on(
        listeners: from_app::Listeners,
        address: Address,
        hostname: Option<Hostname>,
        records: Records,
        github: Github,
    ) -> Self {
        let developer = Developer::default();
        Server {
            address: SocketAddr::from((Ipv4Addr::LOCALHOST, address.port())),
            listeners: listeners.into(),
            api: Api::new(records, github, developer.clone()).run_by_the_app(),
            names: Names::FromApp { address, hostname },
            developer,
            sweep_every: handover::SWEEP_EVERY,
            say: Say::standard_error(),
        }
    }

    /// The sign-in link: the dashboard's URL with the one-time token as its fragment.
    ///
    /// **For `review-desk serve` to print to a terminal and for nothing else.** It is the
    /// developer's way in, so it goes in no API response, no other command's output and no
    /// log — see [`crate::developer`]. `None` once the token is spent.
    pub fn sign_in_url(&self) -> Option<String> {
        self.developer
            .token()
            .map(|token| format!("{}#sign-in={token}", self.url()))
    }

    /// Whether changes are taken, and when a page was last used.
    pub fn shared(&self) -> &Shared {
        self.api.shared()
    }

    /// The one-time token itself, for a test to trade the way the page does.
    pub fn sign_in_token(&self) -> Option<String> {
        self.developer.token()
    }

    /// Also answer to one name a reverse proxy in front of this server forwards.
    ///
    /// `None` leaves the server answering only to the address it bound, which is what
    /// every caller that does not pass `--hostname` gets. See [`crate::hostname`] for
    /// what this widens and what it deliberately does not.
    pub fn also_answering_to(mut self, named: Option<Hostname>) -> Self {
        if let Names::ByHand { proxied, .. } = &mut self.names {
            *proxied = named;
        }
        self
    }

    /// Read what each review's session is doing from this Allele.
    ///
    /// Not asked for, the server asks no Allele and every review's session reads as
    /// having none — which is what the tests get, and what `review-desk serve` gets on a
    /// machine whose Allele socket is not there. See [`crate::allele`].
    pub fn reading_sessions_from(mut self, allele: Allele) -> Self {
        self.api = self.api.reading_sessions_from(allele);
        self
    }

    /// Read this Mac's role here, and answer only as the Mac it was started for.
    ///
    /// Not asked for, this is a Mac that was never joined with another, which is what the
    /// tests get. See [`Api::records_mac`].
    pub fn on_the_mac(mut self, this_mac: ThisMac) -> Self {
        self.api = self.api.on_the_mac(this_mac);
        self
    }

    /// Show the rules this rulebook holds.
    ///
    /// Not asked for, the server reads none and the Rules screen shows this record's own,
    /// which is what the tests get. See [`crate::rulebook`].
    pub fn reading_rules_from(mut self, rulebook: Rulebook) -> Self {
        self.api = self.api.reading_rules_from(rulebook);
        self
    }

    /// Sweep for questions to hand over this often, rather than every fifteen seconds.
    ///
    /// For the tests, which cannot wait fifteen seconds for each sweep.
    pub fn sweeping_every(mut self, every: Duration) -> Self {
        self.sweep_every = every;
        self
    }

    /// Say that Allele is too old to hand a question over here, rather than on standard
    /// error. For the tests, which read it back.
    pub fn saying_to(mut self, say: Say) -> Self {
        self.say = say;
        self
    }

    /// Start the handover thread, when there is an Allele socket to ask (DEV-1383), and
    /// give the API the way to nudge it.
    fn start_handover(&mut self) -> Option<handover::Running> {
        let (nudger, running) = Handover::new(
            self.api.records().clone(),
            self.api.allele().clone(),
            self.say.clone(),
        )
        .heeding(self.api.shared().clone())
        .on_the_mac(self.api.this_mac().clone())
        .start(self.sweep_every)?;
        self.api = self.api.clone().handing_over_through(nudger);
        Some(running)
    }

    /// The address actually bound.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The URL to open, which is what `review-desk serve` prints.
    pub fn url(&self) -> String {
        format!("http://{}/", self.address)
    }

    /// Answer requests until the process ends.
    ///
    /// **Synchronous, and it owns its runtime.** Nothing above this — not `serve.rs`, not
    /// `main` — is async or knows that a runtime exists, which is what keeps the choice of
    /// transport a detail of this file.
    pub fn serve(mut self) {
        let _handover = self.start_handover();
        // By hand it stops when the process does: `_never` is held and nothing is sent.
        let (_never, stop) = watch::channel(false);
        runtime().block_on(run(self.listeners, self.api, self.names, stop, || None));
    }

    /// Answer requests until `stop` turns true, then finish what is being answered.
    ///
    /// No new request is taken from then on. An answer has until `grace` is over, and so has
    /// the handover thread, which is told at the same moment; whatever is left is dropped,
    /// because the Millryte app is waiting for this process to end.
    pub(crate) fn serve_until(mut self, stop: watch::Receiver<bool>, grace: Duration) {
        let handover = self.start_handover();
        let shared = self.api.shared().clone();
        let mut deadline = None;
        let runtime = runtime();
        runtime.block_on(run(self.listeners, self.api, self.names, stop, || {
            shared.stop_starting_work();
            if let Some(handover) = &handover {
                handover.tell_to_stop();
            }
            deadline = Some(Instant::now() + grace);
            deadline
        }));
        if let (Some(handover), Some(deadline)) = (handover, deadline) {
            handover.wait_until(deadline);
        }
        // Not dropped, which would wait for a read of GitHub that is still going.
        runtime.shutdown_background();
    }

    /// Answer requests on a background thread, handing back a handle that stops them.
    ///
    /// This is how the tests drive a real server over a real socket: the acceptance
    /// criteria are about what a client sees on `127.0.0.1`, and a test that called the
    /// handlers directly would not have checked that.
    pub fn spawn(mut self) -> Running {
        let handover = self.start_handover();
        let address = self.address;
        let (stopping, stop) = watch::channel(false);

        let worker = thread::Builder::new()
            .name("review-desk-http".to_string())
            .spawn(move || {
                runtime().block_on(run(self.listeners, self.api, self.names, stop, || None));
            })
            .expect("spawning the HTTP thread");

        Running {
            address,
            stopping,
            worker: Some(worker),
            _handover: handover,
        }
    }
}

/// The runtime every server runs on.
///
/// **One thread, on purpose.** Connections are futures rather than threads, so one thread
/// serves as many at once as a browser cares to open — which is the whole point, since a
/// fixed count of serving threads is what the previous transport ran out of. Everything
/// that blocks goes to [`tokio::task::spawn_blocking`] instead, and that pool grows on
/// demand.
fn runtime() -> tokio::runtime::Runtime {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("building the HTTP runtime")
}

/// Serve every listener, all the same way, until `stop` turns true.
///
/// `stopping` is called at that moment, and says until when the requests being answered may
/// go on. `None` drops them.
async fn run(
    listeners: Vec<TcpListener>,
    api: Api,
    names: Names,
    stop: watch::Receiver<bool>,
    stopping: impl FnOnce() -> Option<Instant>,
) {
    // One handler for everything. The router does no matching, because `route.rs` already
    // does it from a method and a path and is the contract's own account of what the
    // routes are — a second table here would be a second thing to keep true.
    //
    // **There are no layers.** Not a logging one, not a compression one and emphatically
    // not a permissive CORS one: `guard.rs` is the only thing that decides who may talk
    // to this server, and middleware that answered first, or added headers of its own,
    // would be a second rule in a place nobody looks.
    let app = Router::new()
        .fallback(answer)
        .with_state(Desk { api, names });

    let mut serving = JoinSet::new();
    for listener in listeners {
        listener
            .set_nonblocking(true)
            .expect("the listening socket could not be made non-blocking");
        let listener = tokio::net::TcpListener::from_std(listener)
            .expect("the listening socket could not join the runtime");
        #[cfg(unix)]
        let listener = {
            use std::os::fd::AsRawFd;
            let shared = listener.as_raw_fd();
            // The listener too, or the next `accept` could block. Its number is good here:
            // this runs inside the listener's own `accept`.
            listener.tap_io(move |connection| {
                never_block(connection.as_raw_fd());
                never_block(shared);
            })
        };
        serving.spawn(
            axum::serve(listener, app.clone())
                .with_graceful_shutdown(told(stop.clone()))
                .into_future(),
        );
    }
    drop(app);

    told(stop).await;
    if let Some(deadline) = stopping() {
        let finished = async { while serving.join_next().await.is_some() {} };
        let _ = tokio::time::timeout_at(deadline.into(), finished).await;
    }
}

/// Until this turns true. A sender that is gone will never say so.
async fn told(mut stop: watch::Receiver<bool>) {
    if stop.wait_for(|stop| *stop).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Make sure that reading or accepting on this socket cannot stop the one thread everything is
/// served on.
///
/// The Millryte app shares the listener and so its mode, and on macOS a connection copies the
/// listener's. The runtime relies on both being non-blocking and checks neither.
#[cfg(unix)]
fn never_block(socket: std::os::fd::RawFd) {
    let mut on: libc::c_int = 1;
    // SAFETY: the caller holds the socket open, and `on` outlives the call.
    unsafe { libc::ioctl(socket, libc::FIONBIO, &mut on) };
}

/// A server answering requests on its own thread.
#[derive(Debug)]
pub struct Running {
    address: SocketAddr,
    stopping: watch::Sender<bool>,
    worker: Option<thread::JoinHandle<()>>,
    /// Stopped after the HTTP thread, by being dropped with this.
    _handover: Option<handover::Running>,
}

impl Running {
    /// The address bound.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The base URL, with no trailing path.
    pub fn base(&self) -> String {
        format!("http://{}", self.address)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // A value that stays, so it cannot be sent too early: a handle dropped before the
        // runtime thread has reached its `await` still stops it.
        self.stopping.send_replace(true);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Answer one request: the API under [`API_PREFIX`], the embedded dashboard everywhere
/// else.
async fn answer(State(desk): State<Desk>, request: Request) -> Response {
    let (parts, body) = request.into_parts();

    let method = parts.method.as_str().to_string();
    let path = parts.uri.path().to_string();
    let query = parts.uri.query().unwrap_or_default().to_string();

    // Collected before the body is read, because the guard decides whether the body is
    // read at all. `into_parts` hands back the body as a stream that nothing has polled,
    // so "before" here is a fact about the code rather than a convention: the bytes are
    // still on the socket until `read_body` below, which only runs once the guard passes.
    let headers: Vec<(String, String)> = parts
        .headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                value.to_str().unwrap_or_default().to_string(),
            )
        })
        .collect();

    // Before anything else, and before the body is touched: a request from somewhere that
    // is not this machine's own browser tab does not get to reach anything.
    //
    // **Above the API branch, not inside it.** It began inside, which left the static
    // branch unguarded — no data leak, since the dashboard bundle is public code, but one
    // rule for the whole server is a thing a reader can check and two rules is not.
    match guard::check(&desk.names, &method, &headers) {
        Ok(guard::Passed::Answer) => {}
        Ok(guard::Passed::Redirect(address)) => return redirect(&address, &parts.uri),
        Err(refusal) => return refused(&refusal),
    }

    // Before the store is asked anything, and for `/health` too.
    if let Err(refusal) = desk.api.records_mac() {
        return refused(&refusal);
    }

    // The two the Millryte app and the page use, at the root and not in the contract.
    // Written as `path == "..."`, because the test of docs/page-changes.txt reads them here.
    if path == "/health" && matches!(method.as_str(), "GET" | "HEAD") {
        let api = desk.api.clone();
        return match tokio::task::spawn_blocking(move || api.running_health()).await {
            Ok((status, document)) => json_response(status, &document),
            Err(_) => failed_while_answering(),
        };
    }
    if path == "/use" && method == "POST" {
        let used = match guard::names_its_origin(&headers) {
            Ok(()) => read_body(&parts, body).await,
            Err(refusal) => Err(refusal),
        };
        return match used.and_then(|body| desk.api.used(&body)) {
            Ok(()) => respond(204, Vec::new(), ""),
            Err(refusal) => refused(&refusal),
        };
    }

    if let Some(rest) = api_path(&path) {
        let rest = rest.to_string();
        let body = match read_body(&parts, body).await {
            Ok(body) => body,
            Err(error) => return refused(&error),
        };

        // The one place blocking work leaves the runtime. `Api::answer` takes the store's
        // mutex and talks to SQLite, so running it here would stall every other
        // connection this thread is serving.
        let api = desk.api.clone();
        let cookie = developer::cookie_from(&headers);
        // Two of them are as unreadable as a broken one: neither may win.
        let mut callers = headers
            .iter()
            .filter(|(name, _)| name == review_desk_store::CALLER_HEADER)
            .map(|(_, value)| value.clone());
        let caller = match (callers.next(), callers.next()) {
            (Some(_), Some(_)) => Some(String::new()),
            (one, _) => one,
        };
        let answered = tokio::task::spawn_blocking(move || {
            api.answer(
                &method,
                &rest,
                &query,
                &body,
                cookie.as_deref(),
                caller.as_deref(),
            )
        })
        .await;

        match answered {
            Ok(Answered {
                file: Some((bytes, mime)),
                ..
            }) => {
                let mut response = respond(200, bytes, mime);
                // An evidence file is a picture or a recording, and is never run: a policy
                // of its own, stricter than the pages', if anything opens it as a page.
                response.headers_mut().insert(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static("sandbox; default-src 'none'"),
                );
                response
            }
            Ok(Answered {
                status,
                document,
                set_cookie,
                file: None,
            }) => {
                let mut response = json_response(status, &document);
                if status == Code::Updating.status() {
                    try_again_soon(&mut response);
                }
                if let Some(value) = set_cookie.and_then(|v| HeaderValue::from_str(&v).ok()) {
                    response.headers_mut().insert(header::SET_COOKIE, value);
                }
                response
            }
            // The blocking task panicked, which `Records` already turns into a refusal for
            // a poisoned lock. Reaching here means something else did, and the one honest
            // thing to say is that the request was not answered.
            Err(_) => failed_while_answering(),
        }
    } else if method == "GET" || method == "HEAD" {
        page_response(&path)
    } else {
        // The dashboard is static files. Anything that is not a read of one is a mistake
        // about where the API lives, and saying so is more use than a bare 405.
        json_response(
            404,
            &ApiError::not_found(format!(
                "{method} {path} is not an endpoint; the API is under {API_PREFIX}"
            ))
            .document(),
        )
    }
}

fn refused(refusal: &ApiError) -> Response {
    json_response(refusal.status(), &refusal.document())
}

fn failed_while_answering() -> Response {
    refused(&ApiError::store_unavailable(
        "the request failed while it was being answered",
    ))
}

/// An update is over in moments, so the caller is told when to ask again.
fn try_again_soon(response: &mut Response) {
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
}

/// The same page at the address the app gave.
///
/// `307`, and not kept: a browser remembers a `301`, and would still follow it when the
/// server runs without the app and answers at `127.0.0.1`.
fn redirect(address: &str, uri: &axum::http::Uri) -> Response {
    let path = uri.path_and_query().map_or("/", |both| both.as_str());
    let mut response = respond(307, Vec::new(), "");
    let headers = response.headers_mut();
    if let Ok(location) = HeaderValue::from_str(&format!("{address}{path}")) {
        headers.insert(header::LOCATION, location);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The part of a path after the API prefix, when the path is an API path at all.
///
/// The boundary matters more than it looks. A bare `strip_prefix` makes any path that
/// merely *starts with* `/api/v1` an API call, so `POST /api/v1reviews` would strip to
/// `reviews` and really create a review, and `GET /api/v1health` would answer the health
/// endpoint. The remainder has to be empty or start with a separator.
fn api_path(path: &str) -> Option<&str> {
    match path.strip_prefix(API_PREFIX) {
        Some("") => Some("/"),
        Some(rest) if rest.starts_with('/') => Some(rest),
        _ => None,
    }
}

/// Read a request body, refusing one that is larger than [`MAX_BODY`] with a `413`.
///
/// The stated length is checked before a byte is read, so a request that announces more
/// than the limit is refused rather than read and then thrown away. The same limit holds
/// for what actually arrives, which is what catches a body that stated no length.
///
/// A body that breaks off is a `400`.
async fn read_body(parts: &axum::http::request::Parts, body: Body) -> Result<Vec<u8>, ApiError> {
    if let Some(length) = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
    {
        if length > MAX_BODY {
            return Err(ApiError::too_large());
        }
    }

    let mut request = Request::new(body);
    DefaultBodyLimit::max(MAX_BODY as usize).apply(&mut request);
    match Bytes::from_request(request, &()).await {
        Ok(bytes) => Ok(bytes.to_vec()),
        Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(ApiError::too_large()),
        Err(error) => Err(ApiError::bad_request(format!(
            "the request body could not be read: {}",
            error.body_text()
        ))),
    }
}

/// The headers every response carries, whatever it is.
///
/// **Nothing may frame this server.** The guard stops another origin *talking* to the
/// API; it cannot stop one *embedding* the dashboard, because a click stolen through a
/// transparent iframe produces a request that genuinely comes from the dashboard's own
/// origin with the right content type — every check passes, because nothing is wrong with
/// the request. What is wrong is that the developer did not mean to make it.
///
/// That matters here for the same reason the guard does. The draft screen's approve
/// control posts to `/draft/approve`, and an approved draft is what a review session
/// publishes to GitHub under the developer's name. One stolen click on a draft at `ready`
/// publishes a review they never read, and the draft is immutable afterwards.
///
/// Both headers, not one: `X-Frame-Options` is what older browsers honour and
/// `frame-ancestors` is what the CSP-aware ones prefer. Neither costs anything here —
/// this server has no reason to be embedded anywhere, ever.
///
/// **The same policy says which scripts a page may run** (DEV-1729): the files this server
/// serves, and the inline scripts of the built page, each by its hash. There is no
/// `'unsafe-inline'` and no `'unsafe-eval'`, and a library that wants one is the wrong
/// library. Styles, pictures and fonts are not restricted: mermaid writes styles into its
/// drawings, and a draft may show a picture from GitHub.
///
/// `nosniff` holds a browser to the content type that was sent.
fn headers_on_everything() -> [(HeaderName, HeaderValue); 3] {
    static POLICY: OnceLock<HeaderValue> = OnceLock::new();
    let policy = POLICY.get_or_init(|| {
        let mut scripts = vec!["'self'".to_string()];
        scripts.extend(assets::script_hashes());
        HeaderValue::from_str(&format!(
            "script-src {}; object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
            scripts.join(" ")
        ))
        .expect("a hash is plain text")
    });
    [
        (header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")),
        (header::CONTENT_SECURITY_POLICY, policy.clone()),
        (
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ),
    ]
}

/// One response, with the content type it was given and the headers everything carries.
///
/// Every response this server sends is built here, which is what makes "these
/// headers are on everything" one line rather than a rule to remember at each `return`.
fn respond(status: u16, body: Vec<u8>, mime: &str) -> Response {
    let mut response = Response::new(Body::from(body));

    *response.status_mut() =
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);

    let headers = response.headers_mut();
    // Nothing to say about a body that is not there.
    if let Some(value) = HeaderValue::from_str(mime)
        .ok()
        .filter(|_| !mime.is_empty())
    {
        headers.insert(header::CONTENT_TYPE, value);
    }
    for (name, value) in headers_on_everything() {
        headers.insert(name, value);
    }

    response
}

/// A JSON response, with the one header a JSON client needs.
fn json_response(status: u16, document: &serde_json::Value) -> Response {
    let body = serde_json::to_vec(document).unwrap_or_else(|_| {
        br#"{"code":"store_unavailable","message":"the response could not be serialised"}"#.to_vec()
    });

    respond(status, body, "application/json; charset=utf-8")
}

/// A response from the embedded dashboard, or the page that says there is none.
fn page_response(path: &str) -> Response {
    let (status, body, mime) = match assets::resolve(path) {
        assets::Served::File { bytes, mime } => (200, bytes.to_vec(), mime),
        // 200, not 404: the binary is working exactly as built, and a 404 here would
        // read as a bug in the server rather than a build without a front end.
        assets::Served::NotBuilt => (
            200,
            assets::NOT_BUILT_PAGE.as_bytes().to_vec(),
            "text/html; charset=utf-8",
        ),
        assets::Served::Missing => (404, b"not found".to_vec(), "text/plain; charset=utf-8"),
    };

    respond(status, body, mime)
}
