//! Which Mac and agent a call comes from. **The one place that reads it.**
//!
//! The Millryte app hands it over in [`CALLER_ENV_VAR`], as one JSON object, so it is there
//! whole or not at all. The Mac with the records builds that object: the Mac's id is the key
//! it was approved with, and is never something the other Mac said about itself. The rule is
//! in the agreement between the app and its tools.
//!
//! | The object | The call |
//! |---|---|
//! | is not there | was made on the Mac with the records. [`this_mac`] says which that is, when Macs are joined |
//! | says `here: true` | was made on the Mac with the records, which has been joined |
//! | says `here: false` | came from another Mac |
//! | cannot be read, has another `format`, names no Mac, or does not fit `mac.json` | is refused. It is never taken for a local one |
//!
//! **With the object there, everything comes from it**, also when a field is null. Without it,
//! the folder and the environment say who calls, as they always did.
//!
//! **An agent in Allele is known by its Mac and its workspace.** The workspace stays for as long
//! as the Allele session does, and Claude's session id changes after `/clear`. The session
//! counts only for an agent that has no workspace.
//!
//! It stops mistakes and is not a login: a program on the Mac with the records can set any
//! variable.

use std::path::Path;

use serde::Deserialize;

use crate::error::{Result, StoreError};
use crate::normalise;
use crate::this_mac::{this_mac, MacName};

/// The variable the app hands the caller over in.
pub const CALLER_ENV_VAR: &str = "MILLRYTE_CALLER";

/// The header a page request from another Mac has it in, in lower case.
pub const CALLER_HEADER: &str = "millryte-caller";

/// The session of an agent on this Mac, as Allele names it. Read only where Macs are joined.
const ALLELE_SESSION_ENV_VAR: &str = "ALLELE_SESSION_ID";

/// The session of an agent on this Mac, as Claude Code names it.
const LOCAL_SESSION_ENV_VAR: &str = "CLAUDE_CODE_SESSION_ID";

/// The only form of the object this build reads.
const FORMAT: i64 = 1;

/// Who is calling.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Caller {
    /// The Mac, or `None` when the Mac with the records was never joined with another.
    pub mac: Option<CallingMac>,
    /// The Allele project and workspace the agent works in, or `None` outside Allele.
    pub project: Option<String>,
    pub workspace: Option<String>,
    /// The session, to show, and to know an agent outside Allele by.
    pub session: Option<String>,
}

/// A Mac, as the Mac with the records knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallingMac {
    /// Stable and opaque. The only thing two Macs are compared by.
    pub id: String,
    /// To show. It can change.
    pub name: String,
    /// Whether it is the Mac with the records.
    pub here: bool,
    /// Whether the user lets it sign off. It gives nothing by itself: see
    /// [`Caller::may_sign_off`].
    pub sign_off: bool,
}

/// The object, as far as this tool needs it. Other fields are left to who needs them.
#[derive(Deserialize)]
struct Handed {
    format: i64,
    #[serde(default)]
    mac: serde_json::Value,
    #[serde(default)]
    mac_name: serde_json::Value,
    here: Option<bool>,
    project: Option<String>,
    workspace: Option<String>,
    session: Option<String>,
    sign_off: Option<bool>,
}

impl Caller {
    /// The caller of this command. `said` is the session the command line names, which counts
    /// only when the app hands nothing over.
    pub fn of_this_command(said: Option<&str>) -> Result<Self> {
        let handed = match std::env::var(CALLER_ENV_VAR) {
            Ok(handed) => Some(handed),
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(_)) => return Err(unreadable("it is not text")),
        };
        let records = this_mac()?;
        let of_allele = records
            .as_ref()
            .and_then(|_| std::env::var(ALLELE_SESSION_ENV_VAR).ok())
            .filter(|id| !id.trim().is_empty());
        let local = of_allele.or_else(|| std::env::var(LOCAL_SESSION_ENV_VAR).ok());
        let folder = std::env::current_dir().unwrap_or_default();
        Self::from_parts(handed.as_deref(), said, local.as_deref(), &folder, records)
    }

    /// The caller of this page request. `handed` is the [`CALLER_HEADER`] it came with.
    ///
    /// Without one it was made on the Mac with the records, by a page that has no workspace.
    /// `records` is that Mac, when Macs are joined.
    pub fn of_this_request(handed: Option<&str>, records: Option<MacName>) -> Result<Self> {
        Self::from_parts(handed, None, None, Path::new(""), records)
    }

    /// Whether the Mac may do what the user signs for. **It only takes away**: whoever may
    /// still needs the page's own sign-in.
    pub fn may_sign_off(&self) -> bool {
        self.mac.as_ref().is_none_or(|mac| mac.here || mac.sign_off)
    }

    /// Whether the agent that calls is the one these name, on the same Mac.
    pub(crate) fn is_agent(&self, workspace: Option<&str>, session: Option<&str>) -> bool {
        match &self.workspace {
            Some(mine) => workspace == Some(mine),
            None => {
                workspace.is_none() && self.session.is_some() && self.session.as_deref() == session
            }
        }
    }

    fn from_parts(
        handed: Option<&str>,
        said: Option<&str>,
        local: Option<&str>,
        folder: &Path,
        records: Option<MacName>,
    ) -> Result<Self> {
        let Some(handed) = handed else {
            let (project, workspace) = allele_workspace(folder).unzip();
            return Ok(Caller {
                mac: records.map(|mac| CallingMac {
                    id: mac.id,
                    name: mac.name,
                    here: true,
                    sign_off: true,
                }),
                project,
                workspace,
                session: normalise::optional_fact(said).or(normalise::optional_fact(local)),
            });
        };

        // The format first: another one may have other fields.
        let object: serde_json::Value =
            serde_json::from_str(handed).map_err(|error| unreadable(&error.to_string()))?;
        if object["format"] != FORMAT {
            return Err(unreadable(&format!(
                "its format is {}, and this Review Desk reads {FORMAT}",
                object["format"]
            )));
        }
        let handed: Handed =
            serde_json::from_value(object).map_err(|error| unreadable(&error.to_string()))?;
        debug_assert_eq!(handed.format, FORMAT);

        let mut mac =
            MacName::read(&handed.mac, &handed.mac_name).map_err(|why| unreadable(&why))?;
        let here = handed.here.ok_or_else(|| {
            unreadable("it does not say whether the Mac is the one with the records")
        })?;
        // Otherwise a wrong Mac could be noted for good as the one the old rows belong to.
        if let Some(records) = records {
            if here != (mac.id == records.id) {
                return Err(unreadable(
                    "what it says about the Mac with the records is not what mac.json says",
                ));
            }
            if here {
                // The newest name: the object may be older than the file.
                mac = records;
            }
        }
        Ok(Caller {
            mac: Some(CallingMac {
                id: mac.id,
                name: mac.name,
                here,
                sign_off: handed.sign_off.unwrap_or(false),
            }),
            project: normalise::optional_fact(handed.project.as_deref()),
            workspace: normalise::optional_fact(handed.workspace.as_deref()),
            session: normalise::optional_fact(handed.session.as_deref()),
        })
    }
}

/// The project and workspace of an Allele session's folder: the two names after
/// `.allele/sessions`. `None` anywhere else.
fn allele_workspace(folder: &Path) -> Option<(String, String)> {
    let names: Vec<_> = folder.iter().map(|name| name.to_string_lossy()).collect();
    names.windows(4).find_map(|part| {
        (part[0] == ".allele" && part[1] == "sessions")
            .then(|| (part[2].to_string(), part[3].to_string()))
    })
}

fn unreadable(why: &str) -> StoreError {
    StoreError::UnknownCaller {
        why: why.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two ids in the only form there is.
    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    const LAPTOP: &str = r#"{"format":1,"mac":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","mac_name":"Laptop","here":false,
        "project":"bakery","workspace":"9f2c1a7b","session":"s-b",
        "agent":{"floor":null,"rulebook":null},"sign_off":false,"call":"c-1","lost":[]}"#;

    fn read(handed: Option<&str>) -> Result<Caller> {
        let folder = Path::new("/home/someone/.allele/sessions/portal/78b1a5ed/web");
        Caller::from_parts(handed, Some("s-said"), Some("s-local"), folder, None)
    }

    fn tower() -> MacName {
        MacName {
            id: A.to_string(),
            name: "Tower".to_string(),
        }
    }

    #[test]
    fn without_the_object_the_folder_and_the_session_say_who_calls() {
        let caller = read(None).unwrap();
        assert_eq!(caller.mac, None);
        assert_eq!(caller.project.as_deref(), Some("portal"));
        assert_eq!(caller.workspace.as_deref(), Some("78b1a5ed"));
        assert_eq!(caller.session.as_deref(), Some("s-said"));

        let outside = Path::new("/home/someone/sessions/portal/78b1a5ed");
        let caller = Caller::from_parts(None, None, Some("s-local"), outside, None).unwrap();
        assert_eq!((caller.project, caller.workspace), (None, None));
        assert_eq!(caller.session.as_deref(), Some("s-local"));
    }

    #[test]
    fn with_the_object_nothing_else_counts_not_even_for_a_null_on_this_mac() {
        let caller = read(Some(LAPTOP)).unwrap();
        assert_eq!(caller.mac.as_ref().unwrap().id, B);
        assert_eq!(caller.workspace.as_deref(), Some("9f2c1a7b"));
        assert_eq!(caller.session.as_deref(), Some("s-b"));

        for here in ["true", "false"] {
            let nulls = format!(
                r#"{{"format":1,"mac":"{A}","here":{here},"project":null,"workspace":null,"session":null}}"#
            );
            let caller = read(Some(&nulls)).unwrap();
            assert_eq!(
                (caller.project, caller.workspace, caller.session),
                (None, None, None)
            );
        }
    }

    #[test]
    fn another_mac_signs_off_only_when_the_object_says_that_it_may() {
        fn asked(handed: Option<&str>) -> Caller {
            Caller::from_parts(handed, None, None, Path::new(""), None).unwrap()
        }
        assert!(asked(None).may_sign_off());
        let may = |said: &str| {
            let handed = LAPTOP.replace(r#""sign_off":false"#, said);
            asked(Some(&handed)).may_sign_off()
        };
        assert!(may(r#""sign_off":true"#));
        assert!(!may(r#""sign_off":false"#));
        assert!(!may(r#""sign_off":null"#));
        assert!(!may(r#""other":1"#));
    }

    #[test]
    fn a_caller_that_cannot_be_read_is_refused_and_is_not_a_local_call() {
        for handed in [
            "",
            "{",
            "null",
            "[]",
            "{}",
            r#"{"format":2,"mac":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","here":false}"#,
            r#"{"format":1,"here":false}"#,
            r#"{"format":1,"mac":" ","here":false}"#,
            r#"{"format":1,"mac":null,"here":true}"#,
            r#"{"format":1,"mac":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}"#,
            r#"{"format":1,"mac":7,"here":false}"#,
        ] {
            let refused = read(Some(handed));
            assert!(
                matches!(refused, Err(StoreError::UnknownCaller { .. })),
                "{handed:?} gave {refused:?}"
            );
        }
    }

    #[test]
    fn a_mac_is_named_by_64_hexadecimal_characters_or_the_object_is_refused() {
        for id in ["x", "", &A[1..], &format!("{A}a"), &A.to_uppercase()] {
            let handed = format!(r#"{{"format":1,"mac":"{id}","here":false}}"#);
            assert!(read(Some(&handed)).is_err(), "{id:?}");
        }
    }

    #[test]
    fn on_the_mac_with_the_records_a_call_without_the_object_is_that_mac_s() {
        let folder = Path::new("/home/someone/.allele/sessions/portal/78b1a5ed");
        let caller =
            Caller::from_parts(None, None, Some("s-local"), folder, Some(tower())).unwrap();
        let mac = caller.mac.unwrap();
        assert_eq!((mac.id.as_str(), mac.name.as_str()), (A, "Tower"));
        assert!(mac.here);
        assert_eq!(caller.workspace.as_deref(), Some("78b1a5ed"));
        assert_eq!(caller.session.as_deref(), Some("s-local"));
    }

    #[test]
    fn here_is_true_exactly_for_the_mac_that_mac_json_names() {
        let said = |id: &str, here: bool, records: Option<MacName>| {
            let handed =
                format!(r#"{{"format":1,"mac":"{id}","mac_name":"Old name","here":{here}}}"#);
            Caller::from_parts(Some(&handed), None, None, Path::new(""), records)
        };
        let own = said(A, true, Some(tower())).unwrap().mac.unwrap();
        assert_eq!(own.name, "Tower", "the name in mac.json is the newest");
        let other = said(B, false, Some(tower())).unwrap().mac.unwrap();
        assert_eq!(other.name, "Old name");
        assert!(said(B, true, Some(tower())).is_err());
        assert!(said(A, false, Some(tower())).is_err());
        // Safe mode, which has no mac.json: all four are taken.
        for (id, here) in [(A, true), (B, true), (A, false), (B, false)] {
            assert!(said(id, here, None).is_ok());
        }
    }
}
