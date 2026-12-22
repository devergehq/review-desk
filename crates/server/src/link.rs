//! Giving a sign-in link to the Millryte app, and to nothing else.
//!
//! The app has a named service that macOS gives to the app's own launchd job. This connects
//! to it, says which request it is answering, and gives the link **only as the reply to a
//! message from the app that macOS has checked**. macOS checks the messages a program
//! receives and not the ones it sends, so a link in the first message would reach whoever
//! holds the name, and the refusal would come afterwards.
//!
//! The service and the requirement are built in. They never come from the start line or from
//! the environment, which an agent can set.

use std::time::Duration;

/// How long the app has to ask for the link, **and how long the connection stays open either
/// way**. Closed right after the reply, even behind a send barrier, a busy Mac can tell the
/// app of the closing before it hands over the reply, and the link is lost.
#[cfg(target_os = "macos")]
const WAIT: Duration = Duration::from_secs(5);

/// The app's service.
#[cfg(target_os = "macos")]
const SERVICE: &str = "au.com.deverge.millryte.links";

/// Who may hold it: Apple's chain, a Developer ID certificate, this company, this program.
#[cfg(target_os = "macos")]
const REQUIREMENT: &str = "anchor apple generic and identifier \"au.com.deverge.millryte\" \
     and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
     and certificate leaf[field.1.2.840.113635.100.6.1.13] exists \
     and certificate leaf[subject.OU] = \"X5QKPRCC72\"";

/// How long a link works for.
pub const LASTS: Duration = Duration::from_secs(60);

/// Give `link` to the app, for the `ticket` it sent. An error never holds the link.
#[cfg(target_os = "macos")]
pub fn send(ticket: &str, link: &str) -> Result<(), String> {
    xpc::send(SERVICE, REQUIREMENT, WAIT, ticket, link)
}

/// Millryte is a Mac app, so there is nobody to give it to.
#[cfg(not(target_os = "macos"))]
pub fn send(_ticket: &str, _link: &str) -> Result<(), String> {
    Err("only the Millryte app on a Mac can be given one".to_string())
}

#[cfg(target_os = "macos")]
mod xpc {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::ptr::{from_ref, null, null_mut};
    use std::sync::mpsc::{self, Sender};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    type Object = *mut c_void;

    extern "C" {
        static _NSConcreteStackBlock: c_void;
        static _xpc_type_dictionary: c_void;
        static _xpc_error_connection_interrupted: c_void;
        static _xpc_error_connection_invalid: c_void;
        static _xpc_error_peer_code_signing_requirement: c_void;
        fn xpc_connection_create_mach_service(
            name: *const c_char,
            queue: Object,
            flags: u64,
        ) -> Object;
        fn xpc_connection_set_peer_code_signing_requirement(
            connection: Object,
            requirement: *const c_char,
        ) -> c_int;
        fn xpc_connection_set_event_handler(connection: Object, handler: *const Block);
        fn xpc_connection_resume(connection: Object);
        fn xpc_connection_cancel(connection: Object);
        fn xpc_connection_send_message(connection: Object, message: Object);
        fn xpc_get_type(object: Object) -> *const c_void;
        fn xpc_release(object: Object);
        fn xpc_dictionary_create(keys: *const c_void, values: *const c_void, n: usize) -> Object;
        fn xpc_dictionary_create_reply(message: Object) -> Object;
        fn xpc_dictionary_set_string(object: Object, key: *const c_char, value: *const c_char);
        fn xpc_dictionary_get_string(object: Object, key: *const c_char) -> *const c_char;
    }

    /// A C block that captures one pointer, laid out as the compiler's block ABI says.
    ///
    /// By hand because it is a dozen lines, and the crate for it has had no release inside
    /// the age this project allows a dependency. The capture is a plain pointer, so the block
    /// needs no copy or dispose helper and macOS may copy it byte for byte.
    #[repr(C)]
    struct Block {
        isa: *const c_void,
        flags: c_int,
        reserved: c_int,
        invoke: *const c_void,
        descriptor: *const Descriptor,
        /// An [`Exchange`]. macOS only copies it.
        exchange: *const c_void,
    }

    #[repr(C)]
    struct Descriptor {
        reserved: usize,
        size: usize,
    }

    static DESCRIPTOR: Descriptor = Descriptor {
        reserved: 0,
        size: std::mem::size_of::<Block>(),
    };

    impl Block {
        fn new(invoke: *const c_void, exchange: *const Exchange) -> Self {
            Block {
                isa: &raw const _NSConcreteStackBlock,
                flags: 0,
                reserved: 0,
                invoke,
                descriptor: &DESCRIPTOR,
                exchange: exchange.cast(),
            }
        }
    }

    /// One link and whom it is for. **Never freed**, because macOS may call back after the
    /// wait is over; the link itself is taken out of it by then.
    struct Exchange {
        connection: Object,
        ticket: String,
        link: Mutex<Option<CString>>,
        outcome: Mutex<Sender<Result<(), String>>>,
    }

    impl Exchange {
        fn take_link(&self) -> Option<CString> {
            self.link
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()
        }

        fn end(&self, outcome: Result<(), &str>) {
            let sender = self
                .outcome
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let _ = sender.send(outcome.map_err(str::to_string));
        }
    }

    /// A message from the other side, or the connection's end.
    ///
    /// **A dictionary gets here only from a program that meets the requirement**, which was
    /// set before the connection was used.
    unsafe extern "C" fn heard(block: *const Block, event: Object) {
        let exchange = &*(*block).exchange.cast::<Exchange>();
        if xpc_get_type(event) == &raw const _xpc_type_dictionary {
            let want = xpc_dictionary_get_string(event, c"want".as_ptr());
            if want.is_null() || CStr::from_ptr(want).to_bytes() != exchange.ticket.as_bytes() {
                return;
            }
            let reply = xpc_dictionary_create_reply(event);
            if reply.is_null() {
                return exchange.end(Err("the app asked for it without waiting for an answer"));
            }
            // Once: a second request for the same ticket finds nothing here.
            if let Some(link) = exchange.take_link() {
                xpc_dictionary_set_string(reply, c"link".as_ptr(), link.as_ptr());
                xpc_connection_send_message(exchange.connection, reply);
                exchange.end(Ok(()));
            }
            xpc_release(reply);
        } else if event.cast_const() == &raw const _xpc_error_peer_code_signing_requirement {
            exchange.end(Err("what answered is not the Millryte app"));
        } else if event.cast_const() == &raw const _xpc_error_connection_invalid {
            exchange.end(Err("the Millryte app is not running"));
        } else if event.cast_const() == &raw const _xpc_error_connection_interrupted {
            exchange.end(Err("the Millryte app ended"));
        }
    }

    pub(super) fn send(
        service: &str,
        requirement: &str,
        wait: Duration,
        ticket: &str,
        link: &str,
    ) -> Result<(), String> {
        let c = |text: &str| CString::new(text).map_err(|_| "a zero byte in it".to_string());
        let (service, requirement) = (c(service)?, c(requirement)?);
        let (said_ticket, link) = (c(ticket)?, c(link)?);
        let (outcome, ended) = mpsc::channel();

        // SAFETY: every object is one macOS made here and is released once. The exchange is
        // leaked, so a block called late still finds it.
        unsafe {
            let connection = xpc_connection_create_mach_service(service.as_ptr(), null_mut(), 0);
            // Before anything is sent or received.
            if xpc_connection_set_peer_code_signing_requirement(connection, requirement.as_ptr())
                != 0
            {
                return Err("macOS did not take the check on the app".to_string());
            }
            let exchange: &'static Exchange = Box::leak(Box::new(Exchange {
                connection,
                ticket: ticket.to_string(),
                link: Mutex::new(Some(link)),
                outcome: Mutex::new(outcome),
            }));
            let handler = Block::new(heard as *const c_void, from_ref(exchange));
            xpc_connection_set_event_handler(connection, &handler);
            xpc_connection_resume(connection);

            let hello = xpc_dictionary_create(null(), null(), 0);
            xpc_dictionary_set_string(hello, c"ticket".as_ptr(), said_ticket.as_ptr());
            xpc_dictionary_set_string(hello, c"tool".as_ptr(), c"review-desk".as_ptr());
            xpc_connection_send_message(connection, hello);
            xpc_release(hello);

            let until = Instant::now() + wait;
            let outcome = ended
                .recv_timeout(wait)
                .unwrap_or_else(|_| Err("the Millryte app did not ask for it".to_string()));
            drop(exchange.take_link());
            if outcome.is_ok() {
                std::thread::sleep(until.saturating_duration_since(Instant::now()));
            }
            // Only here, after every send: letting go of it in the handler could be while the
            // first message is still on its way out.
            xpc_connection_cancel(connection);
            xpc_release(connection);
            outcome
        }
    }
    /// `send`, against an app of the test's own — part 7 of Millryte's agreement.
    ///
    /// **Ignored because it needs a Mac with somebody logged in**: it gives launchd a
    /// temporary job, which is the only way to own a named service, and takes it away again.
    /// Run it with `cargo test -p review-desk-server --lib link -- --ignored`.
    ///
    /// The job is this same test binary, copied and signed with no certificate under an
    /// identifier, which is what the requirement here asks for. That the built-in requirement
    /// refuses a program without the company's certificate is the second half.
    #[cfg(test)]
    mod against_launchd {
        use super::super::REQUIREMENT;
        use super::*;
        use std::path::{Path, PathBuf};
        use std::process::Command;

        extern "C" {
            fn xpc_retain(object: Object) -> Object;
            fn xpc_connection_send_message_with_reply(
                connection: Object,
                message: Object,
                queue: Object,
                handler: *const Block,
            );
        }

        const LISTENER: u64 = 1;
        const SERVICE_VAR: &str = "REVIEW_DESK_TEST_LINK_SERVICE";
        const LOG_VAR: &str = "REVIEW_DESK_TEST_LINK_LOG";
        const LINK: &str = "http://review-desk.localhost:7777/#sign-in=THE-SECRET";

        fn note(line: &str) {
            use std::io::Write;
            let log = std::env::var_os(LOG_VAR).unwrap();
            let mut log = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(log)
                .unwrap();
            // In one write, because many tools may be answered at once.
            log.write_all(format!("{line}\n").as_bytes()).unwrap();
        }

        /// A block that captures one connection, or nothing.
        fn block(invoke: *const c_void, captured: Object) -> Block {
            Block::new(invoke, captured.cast_const().cast())
        }

        unsafe extern "C" fn connected(_: *const Block, peer: Object) {
            let peer = xpc_retain(peer);
            xpc_connection_set_event_handler(peer, &block(said_hello as *const c_void, peer));
            xpc_connection_resume(peer);
        }

        unsafe extern "C" fn said_hello(block_of: *const Block, message: Object) {
            if xpc_get_type(message) != &raw const _xpc_type_dictionary {
                return note("closed");
            }
            let text = |key: &CStr| {
                let found = xpc_dictionary_get_string(message, key.as_ptr());
                (!found.is_null()).then(|| CStr::from_ptr(found).to_str().unwrap().to_string())
            };
            let ticket = text(c"ticket").unwrap();
            note(&format!("hello {ticket} from {}", text(c"tool").unwrap()));
            if let Some(link) = text(c"link") {
                note(&format!("too early {link}"));
            }
            let want = xpc_dictionary_create(null(), null(), 0);
            let asked = if ticket == "wrong" {
                "another"
            } else {
                &ticket
            };
            let asked = CString::new(asked).unwrap();
            xpc_dictionary_set_string(want, c"want".as_ptr(), asked.as_ptr());
            // Twice: the second must get nothing.
            for _ in 0..2 {
                xpc_connection_send_message_with_reply(
                    (*block_of).exchange.cast_mut(),
                    want,
                    null_mut(),
                    &block(answered as *const c_void, null_mut()),
                );
            }
        }

        unsafe extern "C" fn answered(_: *const Block, reply: Object) {
            if xpc_get_type(reply) == &raw const _xpc_type_dictionary {
                let link = xpc_dictionary_get_string(reply, c"link".as_ptr());
                if !link.is_null() {
                    note(&format!("got {}", CStr::from_ptr(link).to_str().unwrap()));
                }
            }
        }

        /// The app's side. Only launchd runs it as one: without its service there is nothing
        /// to do.
        #[test]
        #[ignore = "the other half of the test below"]
        fn the_app() {
            let Ok(service) = std::env::var(SERVICE_VAR) else {
                return;
            };
            let service = CString::new(service).unwrap();
            // SAFETY: the connection is never released, and this process ends with the job.
            unsafe {
                let listener =
                    xpc_connection_create_mach_service(service.as_ptr(), null_mut(), LISTENER);
                xpc_connection_set_event_handler(
                    listener,
                    &block(connected as *const c_void, null_mut()),
                );
                xpc_connection_resume(listener);
            }
            std::thread::sleep(Duration::from_secs(60));
        }

        fn run(program: &str, arguments: &[&str]) {
            let output = Command::new(program).args(arguments).output().unwrap();
            assert!(output.status.success(), "{program}: {output:?}");
        }

        /// A temporary launchd job that owns a service of its own name.
        struct Job {
            label: String,
            log: PathBuf,
        }

        fn domain() -> String {
            // SAFETY: it takes nothing and cannot fail.
            format!("gui/{}", unsafe { libc::getuid() })
        }

        impl Job {
            fn start(dir: &Path, name: &str) -> Self {
                let label = format!("test.review-desk.{}.{name}", std::process::id());
                let program = dir.join(name);
                std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
                let signed = program.to_str().unwrap();
                run(
                    "/usr/bin/codesign",
                    &["--force", "--sign", "-", "--identifier", &label, signed],
                );
                let log = dir.join(format!("{name}.log"));
                let plist = dir.join(format!("{name}.plist"));
                std::fs::write(
                    &plist,
                    format!(
                        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{label}</string>
<key>ProgramArguments</key><array><string>{signed}</string><string>--ignored</string><string>--exact</string><string>link::xpc::against_launchd::the_app</string></array>
<key>EnvironmentVariables</key><dict><key>{SERVICE_VAR}</key><string>{label}</string><key>{LOG_VAR}</key><string>{}</string></dict>
<key>MachServices</key><dict><key>{label}</key><true/></dict>
</dict></plist>"#,
                        log.display()
                    ),
                )
                .unwrap();
                run(
                    "/bin/launchctl",
                    &["bootstrap", &domain(), plist.to_str().unwrap()],
                );
                Job { label, log }
            }

            fn requirement(&self) -> String {
                format!("identifier \"{}\"", self.label)
            }

            fn heard(&self) -> String {
                std::fs::read_to_string(&self.log).unwrap_or_default()
            }
        }

        impl Drop for Job {
            fn drop(&mut self) {
                let job = format!("{}/{}", domain(), self.label);
                let _ = Command::new("/bin/launchctl")
                    .args(["bootout", &job])
                    .output();
            }
        }

        #[test]
        #[ignore = "starts a temporary launchd job"]
        fn only_the_app_gets_the_link_and_only_when_it_asks() {
            let dir = tempfile::tempdir().unwrap();
            let wait = Duration::from_secs(5);

            let app = Job::start(dir.path(), "app");
            send(&app.label, &app.requirement(), wait, "T1", LINK).expect("sent");
            let deadline = Instant::now() + wait;
            while !app.heard().contains("got ") && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_millis(300));
            let expected = format!("hello T1 from review-desk\ngot {LINK}\nclosed\n");
            assert_eq!(app.heard(), expected, "once, and only in the reply");

            let short = Duration::from_secs(1);
            let refused = send(&app.label, &app.requirement(), short, "wrong", LINK).unwrap_err();
            assert_eq!(refused, "the Millryte app did not ask for it");
            assert_eq!(app.heard().matches("THE-SECRET").count(), 1);

            let other = Job::start(dir.path(), "other");
            let refused = send(&other.label, REQUIREMENT, wait, "T2", LINK).unwrap_err();
            assert_eq!(refused, "what answered is not the Millryte app");
            std::thread::sleep(Duration::from_millis(300));
            assert!(!other.heard().contains("THE-SECRET"), "{}", other.heard());

            let nobody = format!("{}.nobody", app.label);
            let refused = send(&nobody, REQUIREMENT, wait, "T3", LINK).unwrap_err();
            assert_eq!(refused, "the Millryte app is not running");
        }

        /// Closed right after the reply, a busy Mac loses the link. One connection, timed
        /// from the app's side, shows it without making the Mac busy.
        #[test]
        #[ignore = "starts a temporary launchd job"]
        fn the_connection_stays_open_after_the_reply() {
            let dir = tempfile::tempdir().unwrap();
            let app = Job::start(dir.path(), "patient");
            let (service, requirement) = (app.label.as_str(), app.requirement());
            let wait = Duration::from_secs(5);
            let heard_by = |what: &str, until: Instant| {
                while !app.heard().contains(what) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(20));
                }
                app.heard().contains(what)
            };
            std::thread::scope(|both| {
                let began = Instant::now();
                let sending = both.spawn(|| send(service, &requirement, wait, "T1", LINK));
                assert!(heard_by("got ", began + wait), "{}", app.heard());
                assert!(!heard_by("closed", began + wait - Duration::from_secs(1)));
                sending.join().unwrap().expect("sent");
                assert!(heard_by("closed", Instant::now() + wait), "left open");
            });
        }

        /// The connection's end can arrive while the first message is still on its way out.
        #[test]
        #[ignore = "asks launchd for a service that is not there"]
        fn an_app_that_is_not_there_harms_nothing() {
            let nobody = format!("test.review-desk.{}.nobody", std::process::id());
            for _ in 0..500 {
                let refused = send(&nobody, REQUIREMENT, Duration::from_secs(5), "T", LINK);
                assert_eq!(refused.unwrap_err(), "the Millryte app is not running");
            }
        }
    }
}
