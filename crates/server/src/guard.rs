//! What a request has to prove before it reaches a handler.
//!
//! **Being able to reach the port is the authorisation for reading, and a change needs the
//! developer's cookie as well** — `crate::developer`, DEV-1346 and DEV-1643. That is the
//! contract's position and it is sound — right up to the point where something *else* running
//! on the developer's machine can reach it on their behalf. A web page open in their browser
//! is exactly that thing, and the cookie does not answer it: the page's request would carry
//! the cookie. These checks do.
//!
//! It matters here more than it would on most local servers, because of what this API is.
//! Confirming a brief and approving a draft happen here and nowhere else, and an approved
//! draft is what a review session reads and posts to GitHub **under the developer's
//! name**. A page on `evil.example` that can `POST` to `127.0.0.1:7777` can approve a
//! draft the developer has not read. The decision this project rests on — only the
//! developer signs off — would then be enforced by nothing.
//!
//! Three checks, each closing a different route in:
//!
//! | Check | Closes |
//! |---|---|
//! | `Host` is the address actually bound, or the one host `--hostname` named | DNS rebinding: a name the attacker controls, resolved to 127.0.0.1 |
//! | `Origin`, when present, is this server's own | A page on another origin driving `fetch` or submitting a form |
//! | `Content-Type` is JSON on a write | A plain HTML form, which cannot send one |
//!
//! Each is load-bearing on its own. A form post carries an `Origin` today, so the second
//! covers it — but the third is what makes that a property of the request shape rather
//! than of browser behaviour that could change. **No CORS headers are sent**, by omission
//! and on purpose: there is no origin this API wants to be readable from.
//!
//! **One name may be added to the first check, and nothing may be added to the others.**
//! `review-desk serve --hostname app.review-desk.local` tells this module the single host a
//! reverse proxy in front of it forwards, which is how the dashboard is reached at a name
//! instead of at a port. It is an argument that has to be typed, not a list, an
//! environment variable or a build flag, and `crate::hostname` is where the difference is
//! argued. `crates/server/tests/cross_origin.rs` is the tripwire that keeps it that way.
//!
//! ## Run by the Millryte app
//!
//! The app gives the server a name of its own, `review-desk.localhost`, or a copy's name in
//! safe mode, and the rules are
//! stricter ([`Names::FromApp`]):
//!
//! | `Host` | A read | A write |
//! |---|---|---|
//! | the address the app gave | answered | answered when `Origin` is that address |
//! | the hostname, when names are on | answered | answered when `Origin` is that name, on `https` |
//! | `127.0.0.1`, `localhost` or `[::1]`, with the port | sent on to the address, [`Passed::Redirect`] | `403` |
//! | anything else | refused | refused |
//!
//! So the cookie only ever belongs to one of two hosts, and no other local server on another
//! port of `127.0.0.1` is sent it.
//!
//! ## What this does not stop
//!
//! **Another process on the same machine.** A local program can set any header it likes,
//! so none of this is a defence against code already running as the developer. The
//! developer's cookie (`crate::developer`) narrows that for every change — an agent cannot
//! sign off with one `curl` — and says plainly what it does not stop. What these checks buy
//! is the narrower and more valuable thing: a *web page* cannot reach the API, and a web page
//! is the one attacker that arrives without the developer installing anything.

use std::net::SocketAddr;

use crate::error::ApiError;
use crate::hostname::Hostname;

/// The names this server answers to, which depend on who runs it.
#[derive(Debug, Clone)]
pub enum Names {
    /// Started in a terminal: the address bound, and the one name `--hostname` gave.
    ByHand {
        bound: SocketAddr,
        proxied: Option<Hostname>,
    },
    /// Started by the Millryte app: the address the app gave, and its one name if names are
    /// on.
    FromApp {
        address: Address,
        hostname: Option<Hostname>,
    },
}

/// The address the Millryte app gave: `http://<name>.localhost:<port>`, and nothing after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    name: String,
    port: u16,
}

/// This tool's own name, which its address has unless it is a copy.
pub const OWN_NAME: &str = "review-desk";

/// The tools the app runs. A copy never has one of their names: browsers do not keep cookies
/// apart by port, so signing in to it would overwrite the real tool's sign-in.
const TOOLS: [&str; 4] = ["drafting-desk", OWN_NAME, "floor", "rulebook"];

/// Whether this can be the name of a copy, such as `dd-1642`.
pub fn names_a_copy(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && name
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !TOOLS.contains(&name)
}

impl Address {
    /// Read it, or say why it is not one. Which names are taken is for the caller to say,
    /// with [`Address::is_own`] and [`names_a_copy`].
    pub fn parse(raw: &str) -> Result<Self, String> {
        raw.strip_prefix("http://")
            .and_then(|rest| rest.split_once(".localhost:"))
            .and_then(|(name, port)| {
                Some(Address {
                    name: name.to_string(),
                    port: port.parse().ok()?,
                })
            })
            // Written back and compared, so that `:07777` and the like are not taken.
            .filter(|address| address.port != 0 && address.url() == raw)
            .filter(|address| address.is_own() || names_a_copy(&address.name))
            .ok_or_else(|| format!("{raw:?} is not http://{OWN_NAME}.localhost:<port>"))
    }

    /// Whether it has the tool's own name, rather than a copy's.
    pub fn is_own(&self) -> bool {
        self.name == OWN_NAME
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    fn host(&self) -> String {
        format!("{}.localhost:{}", self.name, self.port)
    }

    /// With no slash at the end, which is how a browser writes it in `Origin`.
    pub fn url(&self) -> String {
        format!("http://{}", self.host())
    }
}

/// A request that may go on.
#[derive(Debug, PartialEq, Eq)]
pub enum Passed {
    /// Answer it.
    Answer,
    /// Send the reader to the same page at this address.
    Redirect(String),
}

/// A request's headers, as name and value.
pub type Headers<'a> = &'a [(String, String)];

/// Find one header, case-insensitively. HTTP header names are not case-sensitive and a
/// check that assumed they were would be bypassed by changing one letter.
fn header<'a>(headers: Headers<'a>, wanted: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
        .map(|(_, value)| value.as_str())
}

/// The host-and-port forms of the loopback address, on this server's port.
///
/// `localhost` is allowed beside the literal address, and that is safe rather than a
/// convenience hole: DNS rebinding works by pointing a name *the attacker controls* at
/// 127.0.0.1, and the browser then sends that name — `evil.example` — in `Host`. It
/// cannot make the browser send `localhost`.
fn loopback_hosts(port: u16) -> [String; 3] {
    // Three exact strings, never a suffix match. The exactness does more work than it
    // looks: it also closes `0.0.0.0:{port}` — which routes to loopback and is the known
    // bypass for local servers — along with `[::ffff:127.0.0.1]`, `foo.localhost` and
    // `localhost.` with a trailing dot. `[::1]` arrives only when the Millryte app runs
    // the server, because by hand the listener binds IPv4 loopback only.
    [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ]
}

/// The host-and-port forms that name this server.
///
/// The address bound, and — when `review-desk serve --hostname` named one — the single
/// host a reverse proxy in front of this server forwards. Still exact strings and still
/// never a suffix match, so naming `app.review-desk.local` does not make
/// `evil.app.review-desk.local` this server. See [`crate::hostname`] for why one named host
/// is not the configurable guard `cross_origin.rs` forbids.
fn own_hosts(bound: SocketAddr, proxied: Option<&Hostname>) -> Vec<String> {
    let mut hosts = loopback_hosts(bound.port()).to_vec();
    if let Some(name) = proxied {
        hosts.push(name.host().to_string());
    }
    hosts
}

/// The origins that are this server.
///
/// The bound address is `http`, because that is what it serves. A named host is `https`
/// and only `https`: it is reached through the proxy, which terminates TLS and sends port
/// 80 to 443, so no browser sending that `Host` is on any other scheme.
fn own_origins(bound: SocketAddr, proxied: Option<&Hostname>) -> Vec<String> {
    let mut origins: Vec<String> = loopback_hosts(bound.port())
        .iter()
        .map(|host| format!("http://{host}"))
        .collect();
    if let Some(name) = proxied {
        origins.push(name.origin());
    }
    origins
}

/// Whether this method changes the record.
fn is_a_write(method: &str) -> bool {
    matches!(method, "POST" | "PUT" | "PATCH" | "DELETE")
}

/// Check a request, by the rules for whoever runs this server.
pub fn check(names: &Names, method: &str, headers: Headers<'_>) -> Result<Passed, ApiError> {
    match names {
        Names::ByHand { bound, proxied } => {
            check_by_hand(*bound, proxied.as_ref(), method, headers).map(|()| Passed::Answer)
        }
        Names::FromApp { address, hostname } => {
            check_from_app(address, hostname.as_ref(), method, headers)
        }
    }
}

/// The table in the module's own words, row by row.
fn check_from_app(
    address: &Address,
    hostname: Option<&Hostname>,
    method: &str,
    headers: Headers<'_>,
) -> Result<Passed, ApiError> {
    let reads = matches!(method, "GET" | "HEAD");
    let host = header(headers, "host").unwrap_or_default();
    let is = |own: &str| host.eq_ignore_ascii_case(own);

    let origin = if is(&address.host()) {
        address.url()
    } else if let Some(name) = hostname.filter(|name| is(name.host())) {
        name.origin()
    } else if loopback_hosts(address.port).iter().any(|own| is(own)) {
        return if reads {
            Ok(Passed::Redirect(address.url()))
        } else {
            Err(ApiError::wrong_address(format!(
                "changes are made at {}, and this one was sent to {host}",
                address.url()
            )))
        };
    } else {
        return Err(ApiError::bad_request(format!(
            "this server answers only to {}, and this request named {host:?}: a name that \
             resolves to the loopback address is not this server",
            address.host()
        )));
    };

    // The origin that goes with this host, and not merely one of the two. A read may leave it
    // out, as browsers do; a write may not.
    match header(headers, "origin") {
        Some(sent) if sent.eq_ignore_ascii_case(&origin) => {}
        None if reads => {}
        sent => {
            return Err(ApiError::bad_request(format!(
                "this API answers only its own origin, {origin}, and this request came from {:?}",
                sent.unwrap_or("nowhere it named")
            )))
        }
    }
    json_on_a_write(method, headers)?;
    Ok(Passed::Answer)
}

/// `POST /use` says where it comes from in either case, so that nothing but a page can.
pub fn names_its_origin(headers: Headers<'_>) -> Result<(), ApiError> {
    header(headers, "origin").map(|_| ()).ok_or_else(|| {
        ApiError::bad_request("only a page reports use, and a page names its Origin")
    })
}

/// Check a request to a server run by hand.
///
/// `proxied` is the single host `review-desk serve --hostname` named, and is `None`
/// unless it was typed. It is the only thing this module is told beyond the address the
/// listener bound; everything else it decides from the request.
///
/// Returns the refusal to serve, or `Ok(())`.
fn check_by_hand(
    bound: SocketAddr,
    proxied: Option<&Hostname>,
    method: &str,
    headers: Headers<'_>,
) -> Result<(), ApiError> {
    // --- Host -----------------------------------------------------------------
    //
    // Absent is refused as firmly as wrong. HTTP/1.1 requires a Host, every browser
    // sends one, and treating "no Host" as "must be fine" would make the check optional
    // for anything that simply left it off.
    let host = header(headers, "host").unwrap_or_default();
    let hosts = own_hosts(bound, proxied);
    if !hosts.iter().any(|own| host.eq_ignore_ascii_case(own)) {
        return Err(ApiError::bad_request(format!(
            "this server answers only to {}, and this request named {host:?}: \
             a name that resolves to the loopback address is not this server",
            hosts.join(", ")
        )));
    }

    // --- Origin ---------------------------------------------------------------
    //
    // Checked on every method, not only on writes. A cross-origin read could not be read
    // back anyway — no CORS headers are sent — but refusing it costs nothing and means
    // the rule is "no other origin talks to this API" rather than a list of verbs.
    if let Some(origin) = header(headers, "origin") {
        // "null" is what a sandboxed frame or a `file://` page sends. It names no origin
        // this server could recognise, so it is not this one.
        let origins = own_origins(bound, proxied);
        if !origins.iter().any(|own| origin.eq_ignore_ascii_case(own)) {
            return Err(ApiError::bad_request(format!(
                "this API answers only its own origin, and this request came from \
                 {origin:?}"
            )));
        }
    }

    json_on_a_write(method, headers)
}

/// A write is JSON, which no form can send.
fn json_on_a_write(method: &str, headers: Headers<'_>) -> Result<(), ApiError> {
    // --- Content-Type on a write ----------------------------------------------
    //
    // **An absent Origin is allowed, and that is a decision rather than an oversight.**
    //
    // The guarantee is stronger than "a browser sends one when the origins differ", which
    // is what an earlier version of this comment claimed. The Fetch standard appends
    // `Origin` to **every request whose method is not GET or HEAD**, same-origin or not —
    // so a *write* with no `Origin` at all is not something a browser can be made to
    // produce. The value may be the string `null`, under `no-referrer` and under the
    // default `strict-origin-when-cross-origin` whenever an https page targets an http
    // URL — which is exactly the evil.example-to-127.0.0.1 case — but `null` is present,
    // and the allowlist above rejects it.
    //
    // What the allowance is really for is everything that is not a browser: `curl`, a
    // script, a review session. Refusing them would stop no attacker. Run by the Millryte
    // app the server refuses them all the same, because a change is only ever the page's.
    //
    // This check then covers the form independently, and is the one that does not depend
    // on browser behaviour staying as it is: a `<form>` can send only
    // `application/x-www-form-urlencoded`, `multipart/form-data` or `text/plain`, and
    // none of them is JSON.
    if is_a_write(method) {
        let content_type = header(headers, "content-type").unwrap_or_default();
        let media_type = content_type.split(';').next().unwrap_or_default().trim();

        if !media_type.eq_ignore_ascii_case("application/json") {
            return Err(ApiError::invalid_value(
                "Content-Type",
                format!("a write to this API is JSON, and this request sent {content_type:?}"),
                "application/json",
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{names_a_copy, Address};

    #[test]
    fn an_address_is_one_name_under_localhost_and_a_port() {
        let address = Address::parse("http://review-desk.localhost:7777").unwrap();
        assert_eq!(address.port(), 7777);
        assert_eq!(address.url(), "http://review-desk.localhost:7777");
        assert!(address.is_own());
        assert!(!Address::parse("http://dd-1643.localhost:7777")
            .unwrap()
            .is_own());
        for raw in [
            "",
            "http://review-desk.localhost",
            "http://review-desk.localhost:0",
            "http://review-desk.localhost:07777",
            "http://review-desk.localhost:+7777",
            "http://review-desk.localhost:7777/",
            "https://review-desk.localhost:7777",
            "http://floor.localhost:7777",
            "http://a.b.localhost:7777",
            "http://localhost:7777",
            "http://127.0.0.1:7777",
        ] {
            assert!(Address::parse(raw).is_err(), "{raw:?} was taken");
        }
    }

    #[test]
    fn a_copy_has_a_name_of_its_own() {
        for name in ["a", "dd-1643", "7", &"x".repeat(63)] {
            assert!(names_a_copy(name), "{name}");
        }
        for name in [
            "",
            "-a",
            "a-",
            "A",
            "a_b",
            "a.b",
            "review-desk",
            "drafting-desk",
            "floor",
            "rulebook",
            &"x".repeat(64),
        ] {
            assert!(!names_a_copy(name), "{name}");
        }
    }
}
