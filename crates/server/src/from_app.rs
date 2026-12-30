//! `serve --from-app`: run by the Millryte app rather than from a terminal.
//!
//! The app opens the port, starts this, and says how to run in one line of JSON on standard
//! input. Later lines say when changes may be made and when the developer wants a sign-in
//! link. **When standard input ends, this ends**, which is how nothing is left running when
//! the app goes, however it goes.
//!
//! The rules are Millryte's agreement with its tools, version [`AGREEMENT`]. Run by hand,
//! none of this file is used.

use std::io::{BufRead, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener};
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;
use std::time::Duration;

use review_desk_store::{MacFile, MacName};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::watch;

use crate::api::AGREEMENT;
use crate::developer::Developer;
use crate::lock::unix::close_on_exec;
use crate::shared::Shared;
use crate::this_mac::ThisMac;
use crate::{link, Address, Allele, Api, Github, Hostname, Records, Rulebook, Server};

/// How long a request being answered may take once this is told to stop.
const GRACE: Duration = Duration::from_secs(3);

/// The two listeners, `127.0.0.1` first and then `::1`.
pub(crate) type Listeners = [TcpListener; 2];

/// Everything the first line said, checked, with the listeners taken.
#[derive(Debug)]
pub struct Start {
    listeners: Listeners,
    address: Address,
    hostname: Option<Hostname>,
    changes: bool,
    /// The Mac this is, when the app has joined it with others.
    mac: Option<MacName>,
    signals: std::fs::File,
}

/// The first line. A field not named here is one this version does not know, and is ignored;
/// so is `end_sign_ins`, because sign-ins are kept in memory and ended with the last run.
#[derive(Debug, Deserialize)]
struct StartLine {
    ports: [i32; 2],
    address: String,
    hostname: Option<String>,
    changes: bool,
    #[serde(default)]
    mac: Value,
}

impl Start {
    /// Wait for the first line and take what it hands over. `Ok(None)` when standard input
    /// ended before there was one.
    ///
    /// **Called before any thread or program is started**, so that none can be given a
    /// listener. While this waits, SIGTERM ends the process at once, with 0.
    pub fn read() -> Result<Option<Self>, String> {
        stop_on_sigterm();
        let mut line = Vec::new();
        let read = std::io::stdin().lock().read_until(b'\n', &mut line);
        if read.is_err() || line.last() != Some(&b'\n') {
            return Ok(None);
        }
        // From here SIGTERM waits its turn, so that it cannot cut an upgrade of the store off.
        let signals = signal_pipe().map_err(|error| format!("no pipe for signals: {error}"))?;
        Self::parse(&line, signals).map(Some)
    }

    fn parse(line: &[u8], signals: std::fs::File) -> Result<Self, String> {
        let line: Value = serde_json::from_slice(line)
            .map_err(|error| format!("the start line is not JSON: {error}"))?;
        // Looked at by itself first: another version's line may have another shape.
        if line["agreement"] != AGREEMENT {
            return Err(format!(
                "the start line follows agreement {}, and Review Desk {} knows {AGREEMENT}",
                line["agreement"],
                env!("CARGO_PKG_VERSION")
            ));
        }
        let line: StartLine = serde_json::from_value(line)
            .map_err(|error| format!("the start line is wrong: {error}"))?;
        let address = Address::parse(&line.address)
            .map_err(|error| format!("the start line's address is wrong: {error}"))?;
        let hostname = line
            .hostname
            .as_deref()
            .map(Hostname::parse)
            .transpose()
            .map_err(|error| format!("the start line's hostname is wrong: {error}"))?;
        let mac = match &line.mac {
            Value::Null => None,
            mac => Some(
                MacName::read(&mac["id"], &mac["name"])
                    .map_err(|why| format!("the start line's mac is wrong: {why}"))?,
            ),
        };
        let safe_mode = review_desk_store::safe_mode();
        if !address.is_own() && !safe_mode {
            return Err(format!(
                "{} is a copy's address, and this is not in safe mode",
                address.url()
            ));
        }
        // The real tool's name, in safe mode, is a trial during an update: nobody signs in to
        // it, and nothing in it changes.
        if address.is_own() && safe_mode && line.changes {
            return Err(format!(
                "safe mode: a copy that takes changes needs a name of its own, not {}",
                address.url()
            ));
        }
        if hostname.is_some() && safe_mode {
            return Err("safe mode: a copy has no hostname".to_string());
        }
        let [four, six] = line.ports;
        if four == six {
            return Err(format!("both listeners are number {four}"));
        }
        Ok(Start {
            listeners: [
                take(four, Ipv4Addr::LOCALHOST.into(), address.port())?,
                take(six, Ipv6Addr::LOCALHOST.into(), address.port())?,
            ],
            address,
            hostname,
            changes: line.changes,
            mac,
            signals,
        })
    }

    /// Whether this Mac has the records of several: the start line names it, or `mac.json` does.
    pub fn is_joined(&self) -> bool {
        self.mac.is_some() || matches!(review_desk_store::this_mac(), Ok(Some(_)))
    }

    /// Why this may not open the store, or `None` when it may: the Mac in the start line is
    /// not the one `mac.json` says has the records. Asked before the store is opened.
    pub fn wrong_mac(&self) -> Option<String> {
        let mac = self.mac.as_ref()?;
        if review_desk_store::safe_mode() {
            return None;
        }
        match review_desk_store::this_mac() {
            Ok(Some(records)) if records.id == mac.id => None,
            Ok(_) => Some(
                "the start line is for another Mac than ~/.millryte/mac.json names as the one \
                 with the records"
                    .to_string(),
            ),
            Err(error) => Some(error.to_string()),
        }
    }

    /// Serve until standard input ends or SIGTERM arrives.
    ///
    /// **Nothing is printed on standard output**, and a sign-in link nowhere at all. `joined`
    /// is [`Start::is_joined`] as it was when `allele` was chosen.
    pub fn serve(self, records: Records, github: Github, allele: Allele, joined: bool) {
        let base = self
            .hostname
            .as_ref()
            .map_or_else(|| self.address.url(), Hostname::origin);
        let trial = self.address.is_own() && review_desk_store::safe_mode();
        let server = Server::on(self.listeners, self.address, self.hostname, records, github)
            .reading_sessions_from(allele)
            .reading_rules_from(Rulebook::installed())
            .on_the_mac(ThisMac::new(MacFile::of_this_user(), self.mac, joined));
        let shared = server.api.shared().clone();
        shared.take_changes(self.changes);
        // Before `/health` is answered for the first time.
        tidy_up(&server.api);

        let (stop, stopped) = watch::channel(false);
        let signalled = stop.clone();
        let mut signals = self.signals;
        spawn("review-desk-signal", move || {
            // Either way there is nothing more to wait for. A second signal finds nobody.
            let _ = std::io::Read::read(&mut signals, &mut [0]);
            signalled.send_replace(true);
        });
        let app = App {
            base,
            shared,
            api: server.api.clone(),
            developer: server.developer.clone(),
            trial,
        };
        spawn("review-desk-app", move || {
            app.listen(std::io::stdin().lock());
            stop.send_replace(true);
        });

        server.serve_until(stopped, GRACE);
    }
}

/// What the app's later lines act on.
#[derive(Debug, Clone)]
struct App {
    base: String,
    shared: Shared,
    api: Api,
    developer: Developer,
    /// A trial during an update, which never takes changes, whatever a later line says.
    trial: bool,
}

impl App {
    /// Do what each line says, until there are no more. A line that is not JSON, and one that
    /// says nothing this version knows, is passed over.
    fn listen(&self, mut input: impl BufRead) {
        let mut line = Vec::new();
        while matches!(input.read_until(b'\n', &mut line), Ok(read) if read > 0) {
            if let Ok(said) = serde_json::from_slice::<Value>(&line) {
                if let Some(taken) = said["changes"].as_bool() {
                    self.shared.take_changes(taken && !self.trial);
                    tidy_up(&self.api);
                }
                if let Some(ticket) = said["open"].as_str() {
                    let (app, ticket) = (self.clone(), ticket.to_string());
                    // By itself, so that a slow answer holds up neither the next line nor
                    // the end.
                    spawn("review-desk-link", move || {
                        app.give_a_link(&ticket, link::send);
                    });
                }
            }
            line.clear();
        }
    }

    /// Make a sign-in link and give it to the app through `send`. What goes wrong is said on
    /// standard error, without the link.
    fn give_a_link(&self, ticket: &str, send: impl FnOnce(&str, &str) -> Result<(), String>) {
        if review_desk_store::safe_mode() {
            return complain("safe mode: no sign-in link is sent to the app");
        }
        let token = match self.developer.new_token(link::LASTS) {
            Ok(token) => token,
            Err(error) => return complain(&format!("no sign-in link could be made: {error}")),
        };
        if let Err(why) = send(ticket, &format!("{}/#sign-in={token}", self.base)) {
            self.developer.forget(&token);
            complain(&format!("the sign-in link was not sent: {why}"));
        }
    }
}

/// What is written as soon as changes are taken: see [`Api::note_this_mac`] and
/// [`Api::remove_unfinished_copies`]. Neither waits for the other, and neither is a reason to
/// stop: `/health` shows that a Mac is missing and the next request notes it, and copies that are
/// left go the next time.
fn tidy_up(api: &Api) {
    if let Err(error) = api.note_this_mac() {
        complain(&format!("the Mac was not noted: {}", error.message));
    }
    if let Err(error) = api.remove_unfinished_copies() {
        complain(&format!(
            "half made copies of evidence files were not removed: {}",
            error.message
        ));
    }
}

/// One line on standard error, and no panic when the app has stopped reading it.
fn complain(line: &str) {
    let _ = writeln!(std::io::stderr(), "review-desk: {line}");
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
    thread::Builder::new()
        .name(name.to_string())
        .spawn(work)
        .expect("spawning a thread");
}

/// Take a listener that was handed over, or say why it is not one.
fn take(fd: i32, on: IpAddr, port: u16) -> Result<TcpListener, String> {
    if fd <= 2 {
        return Err(format!("{fd} is standard input or output, not a listener"));
    }
    // SAFETY: `listen` takes a number. macOS cannot be asked whether a socket is listening;
    // doing it again is harmless on one that is, and fails on anything else.
    if unsafe { libc::listen(fd, 128) } != 0 {
        return Err(format!("{fd} is not a listening socket"));
    }
    // SAFETY: it is open, the app gave it to this process, and nothing else here has it. The
    // two are different numbers.
    let listener = unsafe { TcpListener::from_raw_fd(fd) };
    match listener.local_addr() {
        Ok(address) if address.ip() == on && address.port() == port => {}
        Ok(address) => return Err(format!("{fd} listens on {address}, not {on} port {port}")),
        Err(error) => return Err(format!("{fd} does not say where it listens: {error}")),
    }
    // Before anything is started, or `gh` and the like would keep the port after this ended.
    close_on_exec(fd, true).map_err(|error| format!("{fd}: {error}"))?;
    Ok(listener)
}

/// Where the signal handler writes, once there is somebody to read it.
static TOLD: AtomicI32 = AtomicI32::new(-1);

/// SIGTERM means the same as the end of standard input: before anything is being served, end
/// now with 0, and afterwards say so to the thread that waits.
extern "C" fn on_sigterm(_signal: libc::c_int) {
    // SAFETY: `_exit` and `write` are both async-signal-safe.
    unsafe {
        match TOLD.load(Ordering::SeqCst) {
            -1 => libc::_exit(0),
            fd => {
                libc::write(fd, [0u8].as_ptr().cast(), 1);
            }
        }
    }
}

fn stop_on_sigterm() {
    let handler: extern "C" fn(libc::c_int) = on_sigterm;
    // SAFETY: the handler only makes async-signal-safe calls.
    unsafe { libc::signal(libc::SIGTERM, handler as libc::sighandler_t) };
}

/// A pipe the signal handler writes to. Its write end stays open for good.
fn signal_pipe() -> std::io::Result<std::fs::File> {
    let mut ends = [0; 2];
    // SAFETY: `pipe` fills both numbers, and the read end is given to one owner.
    let read = unsafe {
        if libc::pipe(ends.as_mut_ptr()) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        std::fs::File::from_raw_fd(ends[0])
    };
    close_on_exec(ends[0], true)?;
    close_on_exec(ends[1], true)?;
    TOLD.store(ends[1], Ordering::SeqCst);
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// On a store in memory, which is all these need.
    fn api() -> Api {
        let store = review_desk_store::Store::open(":memory:").unwrap();
        let github = Github::new(review_desk_harvest::gh::Gh::new());
        Api::new(Records::new(store), github, Developer::default())
    }

    fn app() -> App {
        App {
            base: "http://review-desk.localhost:7777".to_string(),
            shared: Shared::default(),
            api: api(),
            developer: Developer::default(),
            trial: false,
        }
    }

    #[test]
    fn each_open_makes_one_link_that_signs_in_once() {
        let app = app();
        let given = Mutex::new(Vec::new());
        for ticket in ["T1", "T2"] {
            app.give_a_link(ticket, |ticket, link| {
                given
                    .lock()
                    .unwrap()
                    .push((ticket.to_string(), link.to_string()));
                Ok(())
            });
        }
        let given = given.into_inner().unwrap();
        assert_eq!((given[0].0.as_str(), given[1].0.as_str()), ("T1", "T2"));
        assert_ne!(given[0].1, given[1].1);
        for (_, link) in given {
            let token = link
                .strip_prefix("http://review-desk.localhost:7777/#sign-in=")
                .unwrap_or_else(|| panic!("{link}"));
            assert!(app.developer.sign_in(token).is_some());
            assert!(app.developer.sign_in(token).is_none(), "once");
        }
    }

    #[test]
    fn a_link_that_was_not_sent_signs_nobody_in() {
        let app = app();
        let mut made = String::new();
        app.give_a_link("T1", |_, link| {
            made = link.rsplit('=').next().unwrap().to_string();
            Err("nobody there".to_string())
        });
        assert_eq!(made.len(), 64);
        assert!(app.developer.sign_in(&made).is_none());
    }

    #[test]
    fn a_line_it_does_not_know_changes_nothing() {
        let app = app();
        app.listen(&b"not json\n{\"later\":1}\n[]\n{\"changes\":false,\"more\":2}\n\xff\n"[..]);
        assert!(!app.shared.changes());
        app.listen(&b"{\"changes\":true}\n"[..]);
        assert!(app.shared.changes());

        let trial = App { trial: true, ..app };
        trial.listen(&b"{\"changes\":true}\n"[..]);
        assert!(!trial.shared.changes());
    }
    /// One request, and the whole answer.
    fn ask(
        port: u16,
        host: &str,
        origin: &str,
        request: (&str, &str, &str),
        cookie: &str,
    ) -> String {
        use std::io::Read;
        let (method, path, body) = request;
        let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        // In one write: a refusal sent before the body arrived would reset the connection.
        let request = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nCookie: {cookie}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        socket.read_to_string(&mut answer).unwrap();
        answer
    }

    /// The link the app is given, opened: the page trades it, and then a change is taken.
    #[test]
    fn the_link_signs_in_at_the_address_and_at_the_hostname() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("review-desk.db");
        let store = review_desk_store::Store::open(&path).unwrap();
        store
            .create_review(review_desk_store::NewReview {
                repo: "acme/portal".to_string(),
                pr: 7,
                head_sha: "c0ffee1".to_string(),
                round: 1,
                ..Default::default()
            })
            .unwrap();
        let (four, six) = std::iter::repeat_with(|| {
            let four = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = four.local_addr().unwrap().port();
            (four, TcpListener::bind(("::1", port)))
        })
        .find_map(|(four, six)| Some((four, six.ok()?)))
        .unwrap();
        let port = four.local_addr().unwrap().port();
        let own = format!("http://review-desk.localhost:{port}");
        let server = Server::on(
            [four, six],
            Address::parse(&own).unwrap(),
            Some(Hostname::parse("app.review-desk.local").unwrap()),
            Records::new(store),
            Github::new(review_desk_harvest::recorded::Recorded::nothing()),
        );
        let app = App {
            developer: server.developer.clone(),
            ..app()
        };
        let (stop, stopped) = watch::channel(false);
        let serving = thread::spawn(move || server.serve_until(stopped, GRACE));

        let own_host = own.strip_prefix("http://").unwrap();
        for (host, origin) in [
            (own_host, own.as_str()),
            ("app.review-desk.local", "https://app.review-desk.local"),
        ] {
            let mut token = String::new();
            app.give_a_link("T1", |_, link| {
                token = link.rsplit('=').next().unwrap().to_string();
                Ok(())
            });
            let trade = serde_json::json!({ "token": token }).to_string();
            let sign_in = ("POST", "/api/v1/developer/sign-in", trade.as_str());
            let dismiss = (
                "POST",
                "/api/v1/reviews/1/dismiss",
                "{\"reason\":\"a test\"}",
            );
            let restore = ("POST", "/api/v1/reviews/1/restore", "{}");

            assert!(ask(port, host, origin, dismiss, "").starts_with("HTTP/1.1 401"));
            let signed_in = ask(port, host, origin, sign_in, "");
            let cookie = signed_in
                .lines()
                .find_map(|line| {
                    line.to_lowercase()
                        .starts_with("set-cookie: ")
                        .then(|| &line[12..])
                })
                .unwrap_or_else(|| panic!("{signed_in}"));
            assert!(
                cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"),
                "{cookie}"
            );
            let cookie = cookie.split(';').next().unwrap();
            for change in [dismiss, restore] {
                let taken = ask(port, host, origin, change, cookie);
                assert!(taken.starts_with("HTTP/1.1 200"), "{host}: {taken}");
            }
            let again = ask(port, host, origin, sign_in, "");
            assert!(again.starts_with("HTTP/1.1 401"), "once: {again}");
            assert!(
                again.contains("Click Review Desk in the Millryte menu"),
                "{again}"
            );
            // Loaded twice by the browser: the second is told that it is signed in.
            let again = ask(port, host, origin, sign_in, cookie);
            assert!(again.starts_with("HTTP/1.1 200"), "{again}");
            assert!(again.contains(r#""already":true"#), "{again}");
            assert!(!again.to_lowercase().contains("set-cookie"), "{again}");
        }
        stop.send_replace(true);
        serving.join().unwrap();
    }
}
