//! Which Mac and agent a call comes from. **The one place that reads it.**
//!
//! The Millryte app hands it over in [`CALLER_ENV_VAR`], as one JSON object, so it is there
//! whole or not at all. The Mac with the records builds that object: the Mac's id is the key
//! it was approved with, and is never something the other Mac said about itself. The rule is
//! in the agreement between the app and its tools.
//!
//! | The object | The call |
//! |---|---|
//! | is not there | was made on the Mac with the records, which has never been joined |
//! | says `here: true` | was made on the Mac with the records, which has been joined |
//! | says `here: false` | came from another Mac |
//! | cannot be read, has another `format`, or names no Mac | is refused. It is never taken for a local one |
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

/// The variable the app hands the caller over in.
pub const CALLER_ENV_VAR: &str = "MILLRYTE_CALLER";

/// The header a page request from another Mac has it in, in lower case.
pub const CALLER_HEADER: &str = "millryte-caller";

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
    mac: Option<String>,
    mac_name: Option<String>,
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
        let local = std::env::var(LOCAL_SESSION_ENV_VAR).ok();
        let folder = std::env::current_dir().unwrap_or_default();
        Self::from_parts(handed.as_deref(), said, local.as_deref(), &folder)
    }

    /// The caller of this page request. `handed` is the [`CALLER_HEADER`] it came with.
    ///
    /// Without one it was made on the Mac with the records, by a page that has no workspace.
    pub fn of_this_request(handed: Option<&str>) -> Result<Self> {
        match handed {
            None => Ok(Caller::default()),
            Some(_) => Self::from_parts(handed, None, None, Path::new("")),
        }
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
    ) -> Result<Self> {
        let Some(handed) = handed else {
            let (project, workspace) = allele_workspace(folder).unzip();
            return Ok(Caller {
                mac: None,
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

        let id = normalise::optional_fact(handed.mac.as_deref())
            .ok_or_else(|| unreadable("it does not name the Mac"))?;
        let here = handed.here.ok_or_else(|| {
            unreadable("it does not say whether the Mac is the one with the records")
        })?;
        Ok(Caller {
            mac: Some(CallingMac {
                name: normalise::optional_fact(handed.mac_name.as_deref())
                    .unwrap_or_else(|| id.clone()),
                id,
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

    const LAPTOP: &str = r#"{"format":1,"mac":"key-b","mac_name":"Laptop","here":false,
        "project":"bakery","workspace":"9f2c1a7b","session":"s-b",
        "agent":{"floor":null,"rulebook":null},"sign_off":false,"call":"c-1","lost":[]}"#;

    fn read(handed: Option<&str>) -> Result<Caller> {
        let folder = Path::new("/home/someone/.allele/sessions/portal/78b1a5ed/web");
        Caller::from_parts(handed, Some("s-said"), Some("s-local"), folder)
    }

    #[test]
    fn without_the_object_the_folder_and_the_session_say_who_calls() {
        let caller = read(None).unwrap();
        assert_eq!(caller.mac, None);
        assert_eq!(caller.project.as_deref(), Some("portal"));
        assert_eq!(caller.workspace.as_deref(), Some("78b1a5ed"));
        assert_eq!(caller.session.as_deref(), Some("s-said"));

        let outside = Path::new("/home/someone/sessions/portal/78b1a5ed");
        let caller = Caller::from_parts(None, None, Some("s-local"), outside).unwrap();
        assert_eq!((caller.project, caller.workspace), (None, None));
        assert_eq!(caller.session.as_deref(), Some("s-local"));
    }

    #[test]
    fn with_the_object_nothing_else_counts_not_even_for_a_null_on_this_mac() {
        let caller = read(Some(LAPTOP)).unwrap();
        assert_eq!(caller.mac.as_ref().unwrap().id, "key-b");
        assert_eq!(caller.workspace.as_deref(), Some("9f2c1a7b"));
        assert_eq!(caller.session.as_deref(), Some("s-b"));

        for here in ["true", "false"] {
            let nulls = format!(
                r#"{{"format":1,"mac":"key-a","here":{here},"project":null,"workspace":null,"session":null}}"#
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
        assert!(Caller::of_this_request(None).unwrap().may_sign_off());
        let may = |said: &str| {
            let handed = LAPTOP.replace(r#""sign_off":false"#, said);
            Caller::of_this_request(Some(&handed))
                .unwrap()
                .may_sign_off()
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
            r#"{"format":2,"mac":"key-b","here":false}"#,
            r#"{"format":1,"here":false}"#,
            r#"{"format":1,"mac":" ","here":false}"#,
            r#"{"format":1,"mac":null,"here":true}"#,
            r#"{"format":1,"mac":"key-b"}"#,
            r#"{"format":1,"mac":7,"here":false}"#,
        ] {
            let refused = read(Some(handed));
            assert!(
                matches!(refused, Err(StoreError::UnknownCaller { .. })),
                "{handed:?} gave {refused:?}"
            );
        }
    }
}
