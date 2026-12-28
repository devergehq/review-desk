//! Questions for sessions on other Macs, through Millryte's socket -- DEV-2001. Against a
//! stand-in that speaks part 9 of the agreement between two Macs, one test for each row of its
//! table.

mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::{seed, start_configured, Harness};
use review_desk_server::allele::SessionStatus;
use review_desk_server::{Allele, ThisMac};
use review_desk_store::{Caller, MacFile, MacName, ReviewLinks, Store};
use serde_json::{json, Value};

const DESKTOP: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LAPTOP: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SESSION: &str = "9f2c1a7b-0000-4000-8000-000000000002";
const OFTEN: Duration = Duration::from_millis(100);

/// What the stand-in says. A test may change it at any time.
#[derive(Default)]
struct Script {
    /// By Mac: the answer to a prompt. An empty one closes the connection without a word.
    prompt: HashMap<&'static str, String>,
    delay: HashMap<&'static str, Duration>,
    status: String,
    status_delay: Duration,
    list: Value,
    seen: Vec<Value>,
}

struct Millryte {
    _dir: tempfile::TempDir,
    path: PathBuf,
    script: Arc<Mutex<Script>>,
}

impl Millryte {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("m")
            .tempdir()
            .expect("a temporary directory");
        let path = dir.path().join("s");
        let listener = UnixListener::bind(&path).expect("binding a socket");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let script = Arc::new(Mutex::new(Script {
            status: state("response_ready"),
            list: list(true, &[SESSION]),
            ..Default::default()
        }));
        let shared = Arc::clone(&script);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let script = Arc::clone(&shared);
                thread::spawn(move || converse(stream, &script));
            }
        });
        Millryte {
            _dir: dir,
            path,
            script,
        }
    }

    fn says(&self, change: impl FnOnce(&mut Script)) {
        change(&mut self.script.lock().unwrap());
    }

    fn prompts(&self) -> Vec<Value> {
        let script = self.script.lock().unwrap();
        let mut seen = script.seen.clone();
        seen.retain(|one| one["op"] == "sessions_prompt");
        seen
    }
}

fn converse(mut stream: UnixStream, script: &Mutex<Script>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let request: Value = serde_json::from_str(&line).unwrap();
        let (reply, delay) = {
            let mut script = script.lock().unwrap();
            script.seen.push(request.clone());
            let mac = request["mac"].as_str().unwrap_or_default();
            match request["op"].as_str().unwrap() {
                "hello" => (
                    json!({"result":"hello","contract_versions":["allele.ext/1"],
                           "granted":["observe","prompt"],"prompt_guards":["unsent_text"]})
                    .to_string(),
                    Duration::ZERO,
                ),
                "sessions_status" => (script.status.clone(), script.status_delay),
                "sessions_list" => (script.list.to_string(), Duration::ZERO),
                "sessions_prompt" => (
                    script.prompt.get(mac).cloned().unwrap_or_else(prompted),
                    script.delay.get(mac).copied().unwrap_or_default(),
                ),
                other => panic!("nobody may ask for {other}"),
            }
        };
        thread::sleep(delay);
        if reply.is_empty() || writeln!(stream, "{reply}").is_err() {
            return;
        }
    }
}

fn prompted() -> String {
    json!({"result":"prompted","session":{"session_id":SESSION}}).to_string()
}

fn state(state: &str) -> String {
    json!({"result":"status","session":{"session_id":SESSION,"state":state,"state_age_secs":5}})
        .to_string()
}

fn error(code: &str) -> String {
    json!({"result":"error","code":code,"message":"no"}).to_string()
}

fn list(reached: bool, sessions: &[&str]) -> Value {
    json!({
        "result": "sessions",
        "sessions": sessions.iter().map(|id| json!({"session_id":id,"mac":LAPTOP,"mac_name":"Laptop"})).collect::<Vec<_>>(),
        "macs": [{"id":DESKTOP,"name":"Desktop","reached":true},{"id":LAPTOP,"name":"Laptop","reached":reached}],
    })
}

fn caller(id: &str, name: &str, sign_off: bool) -> Caller {
    let object =
        json!({"format":1,"mac":id,"mac_name":name,"here":id == DESKTOP,"sign_off":sign_off});
    Caller::of_this_request(Some(&object.to_string()), None).unwrap()
}

/// Both Macs are known, and rows without one are the desktop's.
fn know_both(store: &Store) {
    store.note_mac(&caller(DESKTOP, "Desktop", true)).unwrap();
    store.note_mac(&caller(LAPTOP, "Laptop", false)).unwrap();
}

fn link(store: &Store, review_id: i64, session: &str, mac: Option<&str>) {
    store
        .set_review_links(
            review_id,
            ReviewLinks {
                session_id: Some(session.to_string()),
                session_mac: mac.map(str::to_string),
                ..Default::default()
            },
        )
        .unwrap();
}

/// A server that asks `millryte`, and a review whose session is on the laptop.
fn desk(millryte: &Millryte) -> (Harness, i64) {
    let allele = Allele::across_macs(&millryte.path);
    let harness =
        start_configured(|server| server.reading_sessions_from(allele).sweeping_every(OFTEN));
    know_both(&harness.store);
    let review_id = seed(&harness.store).review_id;
    link(&harness.store, review_id, SESSION, Some(LAPTOP));
    (harness, review_id)
}

fn ask(harness: &Harness, review_id: i64) -> i64 {
    let asked = harness.api(
        "POST",
        &format!("/reviews/{review_id}/messages"),
        Some(&json!({ "step": "draft", "body": "Why?" }).to_string()),
    );
    assert_eq!(asked.status, 201, "{}", asked.text());
    asked.json()["seq"].as_i64().unwrap()
}

fn eventually(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "waited for {what}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// Long enough for several sweeps.
fn some_sweeps() {
    thread::sleep(OFTEN * 8);
}

fn count(harness: &Harness, review_id: i64, seq: i64) -> i64 {
    harness
        .store
        .message(review_id, seq)
        .unwrap()
        .handed_over_count
}

/// Every prompt was the same notice: one id, and one text.
fn one_notice(prompts: &[Value]) {
    assert!(!prompts.is_empty());
    for prompt in prompts {
        assert_eq!(prompt["notice"], prompts[0]["notice"]);
        assert_eq!(prompt["prompt"], prompts[0]["prompt"]);
    }
}

#[test]
fn a_question_goes_to_the_session_on_its_mac_as_one_notice() {
    let millryte = Millryte::new();
    let (harness, review_id) = desk(&millryte);
    let seq = ask(&harness, review_id);
    eventually("the notice", || count(&harness, review_id, seq) == 1);
    some_sweeps();

    let prompts = millryte.prompts();
    assert_eq!(prompts.len(), 1, "{prompts:?}");
    assert_eq!(prompts[0]["mac"], LAPTOP);
    assert_eq!(prompts[0]["session_id"], SESSION);
    let id = prompts[0]["notice"].as_str().unwrap();
    assert!(id.starts_with("review-desk:") && id.len() <= 200, "{id}");
    assert!(!prompts[0]["prompt"].as_str().unwrap().contains("Why?"));
}

#[test]
fn a_session_without_a_mac_is_on_the_mac_that_old_rows_belong_to() {
    let millryte = Millryte::new();
    let (harness, review_id) = desk(&millryte);
    link(&harness.store, review_id, SESSION, None);
    let seq = ask(&harness, review_id);
    eventually("the notice", || count(&harness, review_id, seq) == 1);
    assert_eq!(millryte.prompts()[0]["mac"], DESKTOP);
}

#[test]
fn what_was_not_typed_is_sent_again_as_the_same_notice() {
    // `not_known` and a lost answer may have been typed. The id is what makes it once.
    for first in [
        error("cannot_reach"),
        error("session_busy"),
        error("not_known"),
        error("a_code_from_a_later_version"),
        String::new(),
    ] {
        let millryte = Millryte::new();
        millryte.says(|script| {
            script.prompt.insert(LAPTOP, first.clone());
        });
        let (harness, review_id) = desk(&millryte);
        let seq = ask(&harness, review_id);
        eventually("a second try", || millryte.prompts().len() >= 2);
        assert_eq!(count(&harness, review_id, seq), 0, "{first}");

        millryte.says(|script| {
            script.prompt.insert(LAPTOP, prompted());
        });
        eventually("the notice", || count(&harness, review_id, seq) == 1);
        let sent = millryte.prompts();
        some_sweeps();
        assert_eq!(millryte.prompts().len(), sent.len(), "{first}: sent again");
        one_notice(&sent);
    }
}

#[test]
fn while_an_answer_is_not_known_that_session_gets_nothing_else() {
    let millryte = Millryte::new();
    millryte.says(|script| {
        script.prompt.insert(LAPTOP, error("not_known"));
    });
    let (harness, review_id) = desk(&millryte);
    let first = ask(&harness, review_id);
    eventually("the first", || !millryte.prompts().is_empty());
    let second = ask(&harness, review_id);
    some_sweeps();
    one_notice(&millryte.prompts());

    millryte.says(|script| {
        script.prompt.insert(LAPTOP, prompted());
    });
    eventually("both", || {
        count(&harness, review_id, first) == 1 && count(&harness, review_id, second) == 1
    });
}

#[test]
fn an_unconfirmed_notice_counts_as_delivered_and_is_never_sent_again() {
    let millryte = Millryte::new();
    millryte.says(|script| {
        script
            .prompt
            .insert(LAPTOP, error("prompt_delivery_unconfirmed"));
    });
    let (harness, review_id) = desk(&millryte);
    let seq = ask(&harness, review_id);
    eventually("the notice", || count(&harness, review_id, seq) == 1);
    assert!(harness.store.messages_to_hand_over().unwrap().is_empty());
    some_sweeps();
    assert_eq!(millryte.prompts().len(), 1);
}

#[test]
fn a_notice_is_dropped_when_the_session_has_ended_or_its_mac_was_removed() {
    // The refusal, the state, and the list of that Mac.
    let gone = [
        (error("not_approved"), state("running"), list(true, &[])),
        (error("session_not_live"), state("done"), list(true, &[])),
        (
            error("session_not_live"),
            state("archived"),
            list(true, &[]),
        ),
        (
            error("session_not_found"),
            error("session_not_found"),
            list(true, &[]),
        ),
    ];
    for (refusal, status, list) in gone {
        let millryte = Millryte::new();
        millryte.says(|script| {
            script.prompt.insert(LAPTOP, refusal.clone());
            script.status = status;
            script.list = list;
        });
        let (harness, review_id) = desk(&millryte);
        let seq = ask(&harness, review_id);
        eventually("the drop", || {
            harness.store.messages_to_hand_over().unwrap().is_empty()
        });
        some_sweeps();
        assert_eq!(millryte.prompts().len(), 1, "{refusal}");
        let kept = harness.store.message(review_id, seq).unwrap();
        assert_eq!((kept.handed_over_count, kept.read_at), (0, None));

        // A fresh session is told.
        millryte.says(|script| {
            script.prompt.insert(LAPTOP, prompted());
        });
        link(&harness.store, review_id, "another-session", Some(LAPTOP));
        eventually("the fresh session", || count(&harness, review_id, seq) == 1);
    }
}

#[test]
fn a_notice_stays_when_nothing_proves_that_the_session_has_ended() {
    let kept = [
        (
            error("session_not_live"),
            state("suspended"),
            list(true, &[]),
        ),
        (
            error("session_not_found"),
            error("session_not_found"),
            list(false, &[]),
        ),
        (
            error("session_not_found"),
            error("session_not_found"),
            list(true, &[SESSION]),
        ),
        (
            error("session_not_found"),
            error("session_not_found"),
            json!({"result":"sessions","sessions":[]}),
        ),
        (
            error("session_awaiting_person"),
            state("awaiting_input"),
            list(true, &[SESSION]),
        ),
    ];
    for (refusal, status, list) in kept {
        let millryte = Millryte::new();
        millryte.says(|script| {
            script.prompt.insert(LAPTOP, refusal.clone());
            script.status = status;
            script.list = list.clone();
        });
        let (harness, review_id) = desk(&millryte);
        let seq = ask(&harness, review_id);
        eventually("a try", || !millryte.prompts().is_empty());
        some_sweeps();
        assert_eq!(
            harness.store.messages_to_hand_over().unwrap().len(),
            1,
            "{refusal} {list}"
        );

        millryte.says(|script| {
            script.prompt.insert(LAPTOP, prompted());
            script.status = state("response_ready");
        });
        eventually("the notice", || count(&harness, review_id, seq) == 1);
        one_notice(&millryte.prompts());
    }
}

#[test]
fn a_mac_that_is_slow_does_not_hold_up_another() {
    let millryte = Millryte::new();
    millryte.says(|script| {
        script.delay.insert(LAPTOP, Duration::from_secs(4));
    });
    let (harness, slow) = desk(&millryte);
    let quick = harness
        .store
        .open_review("acme/portal", 9001, "c0ffee1")
        .unwrap()
        .review
        .id;
    link(&harness.store, quick, "on-the-desktop", Some(DESKTOP));
    let first = ask(&harness, slow);
    eventually("the slow one", || !millryte.prompts().is_empty());
    let second = ask(&harness, quick);
    eventually("the quick one", || count(&harness, quick, second) == 1);
    assert_eq!(count(&harness, slow, first), 0);
}

#[test]
fn a_notice_survives_a_restart_and_keeps_its_id() {
    let millryte = Millryte::new();
    millryte.says(|script| {
        script.prompt.insert(LAPTOP, String::new());
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review-desk.db");
    let run = || {
        let mut handover = review_desk_server::Handover::new(
            review_desk_server::Records::new(Store::open(&path).unwrap()),
            Allele::across_macs(&millryte.path),
            review_desk_server::Say::to(|_| {}),
        );
        handover.offer(1, 1);
    };
    let store = Store::open(&path).unwrap();
    know_both(&store);
    let id = store
        .open_review("acme/portal", 7, "c0ffee1")
        .unwrap()
        .review
        .id;
    link(&store, id, SESSION, Some(LAPTOP));
    store
        .ask_session(id, review_desk_store::ReviewLayerName::Draft, "Why?")
        .unwrap();
    run();
    run();
    assert_eq!(millryte.prompts().len(), 2);
    one_notice(&millryte.prompts());
}

#[test]
fn a_socket_that_others_may_open_is_not_asked() {
    let millryte = Millryte::new();
    std::fs::set_permissions(&millryte.path, std::fs::Permissions::from_mode(0o666)).unwrap();
    let laptop = MacName {
        id: LAPTOP.to_string(),
        name: "Laptop".to_string(),
    };
    let reading = Allele::across_macs(&millryte.path)
        .read(SESSION, Some(&laptop))
        .unwrap();
    assert_eq!(reading.status, SessionStatus::Unreachable);
    assert!(millryte.script.lock().unwrap().seen.is_empty());
}

#[test]
fn the_page_says_which_mac_cannot_be_reached_and_never_gone() {
    let millryte = Millryte::new();
    millryte.says(|script| script.status = error("cannot_reach"));
    let (harness, review_id) = desk(&millryte);
    let shown = harness
        .api("GET", &format!("/reviews/{review_id}/session"), None)
        .json();
    assert_eq!(shown["session_mac"], "Laptop");
    assert_eq!(shown["reading"]["status"], "unreachable", "{shown}");

    let fresh = harness.api(
        "POST",
        &format!("/reviews/{review_id}/fresh-session"),
        Some("{}"),
    );
    assert_eq!(fresh.status, 409, "{}", fresh.text());
    assert!(
        fresh.text().contains("Laptop cannot be reached"),
        "{}",
        fresh.text()
    );
}

/// An update may begin while the state of a held session is being asked for. **A notice typed
/// then would be missing from the copy of the store**, and be typed again from it.
#[test]
fn nothing_is_typed_when_an_update_began_while_the_state_was_asked_for() {
    let millryte = Millryte::new();
    millryte.says(|script| {
        script
            .prompt
            .insert(LAPTOP, error("session_awaiting_person"));
        script.status = state("awaiting_input");
    });
    let shared = std::cell::OnceCell::new();
    let harness = start_configured(|server| {
        shared.set(server.shared().clone()).unwrap();
        server
            .reading_sessions_from(Allele::across_macs(&millryte.path))
            .sweeping_every(OFTEN)
    });
    let shared = shared.get().unwrap();
    know_both(&harness.store);
    let review_id = seed(&harness.store).review_id;
    link(&harness.store, review_id, SESSION, Some(LAPTOP));
    let seq = ask(&harness, review_id);
    eventually("it is held", || !millryte.prompts().is_empty());
    some_sweeps();

    let asked = |script: &Script| {
        let of_state = script.seen.iter();
        of_state
            .filter(|one| one["op"] == "sessions_status")
            .count()
    };
    let mut before = 0;
    millryte.says(|script| {
        script.status = state("response_ready");
        script.status_delay = Duration::from_secs(1);
        script.prompt.clear();
        before = asked(script);
    });
    eventually("its state is asked for", || {
        asked(&millryte.script.lock().unwrap()) > before
    });
    shared.take_changes(false);
    let prompts = millryte.prompts().len();
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(millryte.prompts().len(), prompts);

    shared.take_changes(true);
    eventually("it is sent afterwards", || {
        count(&harness, review_id, seq) == 1
    });
}

/// Say in this folder which role the Mac has.
fn role(folder: &std::path::Path, role: &str) {
    let said = match role {
        "records" => json!({"format":1,"role":"records","id":DESKTOP,"name":"Desktop","macs":[]}),
        _ => json!({"format":1,"role":"joined","id":DESKTOP,"name":"Desktop",
                    "records":{"id":LAPTOP,"name":"Laptop"},"macs":[]}),
    };
    std::fs::write(folder.join("new"), said.to_string()).unwrap();
    std::fs::rename(folder.join("new"), folder.join("mac.json")).unwrap();
}

/// **The records went to another Mac while this server runs**, and a question is waiting. Then
/// nothing is typed and nothing is written, whoever it would have asked.
#[test]
fn a_server_whose_mac_has_the_records_no_more_sends_and_writes_nothing() {
    for joined_before in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let millryte = Millryte::new();
        let away = if joined_before {
            role(home.path(), "records");
            error("cannot_reach")
        } else {
            error("session_busy")
        };
        // Without a Mac's name it is Allele here that answers.
        millryte.says(|script| {
            script.prompt.insert(LAPTOP, away.clone());
            script.prompt.insert("", away);
        });
        let harness = start_configured(|server| {
            let allele = if joined_before {
                Allele::across_macs(&millryte.path)
            } else {
                Allele::at(&millryte.path)
            };
            server
                .reading_sessions_from(allele)
                .sweeping_every(OFTEN)
                .on_the_mac(ThisMac::new(
                    MacFile::in_folder(home.path()),
                    None,
                    joined_before,
                ))
        });
        if joined_before {
            know_both(&harness.store);
        }
        let review_id = seed(&harness.store).review_id;
        let on = joined_before.then_some(LAPTOP);
        link(&harness.store, review_id, SESSION, on);
        let seq = ask(&harness, review_id);
        eventually("it is tried", || !millryte.prompts().is_empty());

        role(home.path(), "joined");
        some_sweeps();
        millryte.says(|script| script.prompt.clear());
        let before = millryte.prompts().len();
        some_sweeps();
        assert_eq!(millryte.prompts().len(), before, "{joined_before}");
        assert_eq!(count(&harness, review_id, seq), 0, "{joined_before}");

        // It is this Mac again, so the question is not lost.
        if joined_before {
            role(home.path(), "records");
        } else {
            std::fs::remove_file(home.path().join("mac.json")).unwrap();
        }
        eventually("it is sent", || count(&harness, review_id, seq) == 1);
        if joined_before {
            one_notice(&millryte.prompts());
        }
    }
}

/// The answer to a prompt can come a minute later. **By then an update may be copying the store,
/// or another Mac may have the records**, so what became of the notice is not written. It is
/// asked about again under the same id, and typed once.
#[test]
fn an_answer_that_comes_too_late_is_not_written_and_is_asked_for_again() {
    for because_of_an_update in [true, false] {
        let home = tempfile::tempdir().unwrap();
        role(home.path(), "records");
        let millryte = Millryte::new();
        millryte.says(|script| {
            script.delay.insert(LAPTOP, Duration::from_secs(1));
        });
        let shared = std::cell::OnceCell::new();
        let harness = start_configured(|server| {
            shared.set(server.shared().clone()).unwrap();
            server
                .reading_sessions_from(Allele::across_macs(&millryte.path))
                .sweeping_every(OFTEN)
                .on_the_mac(ThisMac::new(MacFile::in_folder(home.path()), None, true))
        });
        know_both(&harness.store);
        let review_id = seed(&harness.store).review_id;
        link(&harness.store, review_id, SESSION, Some(LAPTOP));
        let seq = ask(&harness, review_id);
        eventually("it is on its way", || !millryte.prompts().is_empty());
        let take = |now: bool| {
            if because_of_an_update {
                shared.get().unwrap().take_changes(now);
            } else {
                role(home.path(), if now { "records" } else { "joined" });
            }
        };
        take(false);
        thread::sleep(Duration::from_millis(1500));
        assert_eq!(count(&harness, review_id, seq), 0, "{because_of_an_update}");
        assert_eq!(millryte.prompts().len(), 1);

        take(true);
        eventually("it is written", || count(&harness, review_id, seq) == 1);
        assert_eq!(millryte.prompts().len(), 2);
        one_notice(&millryte.prompts());
    }
}

/// The same for Allele on this Mac, on one that was joined while it was asked.
#[test]
fn a_late_answer_of_allele_is_not_written_once_another_mac_has_the_records() {
    let home = tempfile::tempdir().unwrap();
    let allele = Millryte::new();
    allele.says(|script| {
        script.delay.insert("", Duration::from_secs(1));
    });
    let harness = start_configured(|server| {
        server
            .reading_sessions_from(Allele::at(&allele.path))
            .sweeping_every(OFTEN)
            .on_the_mac(ThisMac::new(MacFile::in_folder(home.path()), None, false))
    });
    let review_id = seed(&harness.store).review_id;
    link(&harness.store, review_id, SESSION, None);
    let seq = ask(&harness, review_id);
    eventually("it is on its way", || !allele.prompts().is_empty());
    role(home.path(), "joined");
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(count(&harness, review_id, seq), 0);
}
