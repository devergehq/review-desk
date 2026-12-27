//! Which Mac and session a call comes from. **The one place that reads it.**
//!
//! The Millryte app hands it over in [`CALLER_ENV_VAR`], as one JSON object, so it is there
//! whole or not at all. The Mac with the records builds that object: the Mac's id is the key
//! it was approved with, and is never something the other Mac said about itself. The rule is
//! in the agreement between the app and its tools.
//!
//! | The object | The call |
//! |---|---|
//! | is not there | was made on the Mac with the records, which has never been joined |
//! | says `here: true` | was made on the Mac with the records |
//! | says `here: false` | came from another Mac |
//! | cannot be read, has another `format`, or names no Mac | is refused. It is never taken for a local one |
//!
//! It stops mistakes and is not a login: a program on the Mac with the records can set any
//! variable.

use serde::Deserialize;

use crate::error::{Result, StoreError};
use crate::normalise;

/// The variable the app hands the caller over in.
pub const CALLER_ENV_VAR: &str = "MILLRYTE_CALLER";

/// The session of an agent on this Mac, as Claude Code names it.
const LOCAL_SESSION_ENV_VAR: &str = "CLAUDE_CODE_SESSION_ID";

/// The only form of the object this build reads.
const FORMAT: i64 = 1;

/// Who is calling.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Caller {
    /// The Mac, or `None` when the Mac with the records was never joined with another.
    pub mac: Option<CallingMac>,
    /// The session, or `None` when a person typed the command.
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
}

/// The object, as far as this tool needs it. Other fields are left to who needs them.
#[derive(Deserialize)]
struct Handed {
    format: i64,
    mac: Option<String>,
    mac_name: Option<String>,
    here: Option<bool>,
    session: Option<String>,
}

impl Caller {
    /// The caller of this command. `said` is the session the command line names.
    ///
    /// **`said` counts only for a call made on the Mac with the records**, as it does
    /// everywhere else on the command line. On a call from another Mac, neither it nor this
    /// Mac's own environment says anything about the caller.
    pub fn of_this_command(said: Option<&str>) -> Result<Self> {
        let handed = match std::env::var(CALLER_ENV_VAR) {
            Ok(handed) => Some(handed),
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(_)) => return Err(unreadable("it is not text")),
        };
        let local = std::env::var(LOCAL_SESSION_ENV_VAR).ok();
        Self::from_parts(handed.as_deref(), said, local.as_deref())
    }

    fn from_parts(handed: Option<&str>, said: Option<&str>, local: Option<&str>) -> Result<Self> {
        let on_this_mac = || normalise::optional_fact(said).or(normalise::optional_fact(local));
        let Some(handed) = handed else {
            return Ok(Caller {
                mac: None,
                session: on_this_mac(),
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
        let session = normalise::optional_fact(handed.session.as_deref());
        Ok(Caller {
            mac: Some(CallingMac {
                name: normalise::optional_fact(handed.mac_name.as_deref())
                    .unwrap_or_else(|| id.clone()),
                id,
                here,
            }),
            session: if here {
                session.or_else(on_this_mac)
            } else {
                session
            },
        })
    }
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
        "project":"bakery","workspace":"9f2c1a7b","session":"s-b","agent":null,
        "sign_off":false,"call":"c-1"}"#;

    #[test]
    fn a_mac_that_was_never_joined_is_named_by_nothing() {
        let caller = Caller::from_parts(None, None, Some("s-a")).unwrap();
        assert_eq!(caller.mac, None);
        assert_eq!(caller.session.as_deref(), Some("s-a"));

        let said = Caller::from_parts(None, Some("s-said"), Some("s-a")).unwrap();
        assert_eq!(said.session.as_deref(), Some("s-said"));
    }

    #[test]
    fn what_the_caller_says_does_not_count_on_a_call_from_another_mac() {
        let caller = Caller::from_parts(Some(LAPTOP), Some("made-up"), Some("s-here")).unwrap();
        assert_eq!(caller.mac.as_ref().unwrap().id, "key-b");
        assert_eq!(caller.session.as_deref(), Some("s-b"));

        // Nor does it fill a gap.
        let no_session = LAPTOP.replace("\"s-b\"", "null");
        let caller =
            Caller::from_parts(Some(&no_session), Some("made-up"), Some("s-here")).unwrap();
        assert_eq!(caller.session, None);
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
            let refused = Caller::from_parts(Some(handed), Some("s"), Some("s"));
            assert!(
                matches!(refused, Err(StoreError::UnknownCaller { .. })),
                "{handed:?} gave {refused:?}"
            );
        }
    }
}
