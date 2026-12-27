//! Which role this Mac has, and so whether a store may be opened on it. **The one place that
//! reads `mac.json`.**
//!
//! The Millryte app writes `~/.millryte/mac.json` when Macs are joined. The rule is in the
//! agreement between two Macs:
//!
//! | `mac.json` | This Mac |
//! |---|---|
//! | is not there | was never joined with another, and nothing here changes anything |
//! | has the role `records` | has the records, and the file says its id and name |
//! | has the role `joined` | has no store in use. Opening one would split the records, so it is refused |
//! | cannot be read | is refused too. It is never taken for a Mac that was never joined |
//!
//! **Read anew each time**, because a page server and an agent's connection run for days and
//! the Mac may be joined meanwhile. In safe mode it is not read: a copy on trial may run on any
//! Mac.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::{Result, StoreError};
use crate::safe_mode::safe_mode;

/// The only form of the file this build reads.
const FORMAT: i64 = 1;

/// The most characters of a Mac's name that are shown.
const LONGEST_NAME: usize = 60;

/// A Mac by its id, which never changes, and its name, which is only for showing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacName {
    pub id: String,
    pub name: String,
}

impl MacName {
    /// Read `id` and `name`, or say why they name no Mac.
    pub fn read(id: &Value, name: &Value) -> std::result::Result<Self, String> {
        let id = id
            .as_str()
            .filter(|id| is_mac_id(id))
            .ok_or("it does not name the Mac by an id of 64 lower-case hexadecimal characters")?;
        // It is shown between other words, also in what is typed into a session.
        let name: String = name
            .as_str()
            .unwrap_or_default()
            .split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(LONGEST_NAME)
            .collect();
        Ok(MacName {
            name: if name.is_empty() {
                id[..8].to_string()
            } else {
                name
            },
            id: id.to_string(),
        })
    }
}

/// Whether this is a Mac's id: its public key, as 64 lower-case hexadecimal characters.
pub fn is_mac_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Where `mac.json` is looked for.
#[derive(Debug, Clone, Default)]
pub struct MacFile(Place);

#[derive(Debug, Clone, Default)]
enum Place {
    #[default]
    Nowhere,
    OfThisUser,
    In(PathBuf),
}

impl MacFile {
    /// Nowhere: a Mac that was never joined, which is what a test that is not about this wants.
    pub fn none() -> Self {
        MacFile::default()
    }

    /// `~/.millryte`, found as the default store is.
    pub fn of_this_user() -> Self {
        MacFile(Place::OfThisUser)
    }

    /// The folder a test keeps it in.
    pub fn in_folder(folder: impl Into<PathBuf>) -> Self {
        MacFile(Place::In(folder.into()))
    }

    /// This Mac when it has the records of several, or `None` when it was never joined or this
    /// is safe mode. An error on a Mac whose records are elsewhere, or that cannot tell.
    pub fn read(&self) -> Result<Option<MacName>> {
        if safe_mode() {
            return Ok(None);
        }
        match &self.0 {
            Place::Nowhere => Ok(None),
            Place::In(folder) => role_in(folder),
            Place::OfThisUser => role_in(
                &std::env::var_os("HOME")
                    .filter(|home| !home.is_empty())
                    .map(PathBuf::from)
                    .or_else(users_home)
                    .ok_or_else(|| unreadable("the home folder is not known"))?
                    .join(".millryte"),
            ),
        }
    }
}

/// [`MacFile::read`], of this user.
pub fn this_mac() -> Result<Option<MacName>> {
    MacFile::of_this_user().read()
}

fn role_in(folder: &Path) -> Result<Option<MacName>> {
    let path = folder.join("mac.json");
    let text = match std::fs::read(&path) {
        Ok(text) => text,
        // A link that leads nowhere is not "no file".
        Err(error)
            if error.kind() == ErrorKind::NotFound && std::fs::symlink_metadata(&path).is_err() =>
        {
            return Ok(None)
        }
        Err(error) => return Err(unreadable(&error.to_string())),
    };
    let said: Value = serde_json::from_slice(&text).map_err(|_| unreadable("it is not JSON"))?;
    if said["format"] != FORMAT {
        return Err(unreadable(&format!(
            "its format is {}, and this Review Desk reads {FORMAT}",
            said["format"]
        )));
    }
    let named = |mac: &Value| MacName::read(&mac["id"], &mac["name"]).map_err(|e| unreadable(&e));
    match said["role"].as_str() {
        Some("records") => named(&said).map(Some),
        Some("joined") => Err(StoreError::JoinedMac {
            records_on: named(&said["records"])?.name,
        }),
        _ => Err(unreadable(&format!("its role is {}", said["role"]))),
    }
}

fn unreadable(why: &str) -> StoreError {
    StoreError::UnknownRole {
        why: why.to_string(),
    }
}

/// The current user's home folder as the system has it, whatever `HOME` says.
#[cfg(unix)]
pub fn users_home() -> Option<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;

    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: `getpwuid_r` is the re-entrant lookup. It writes only into `entry` and into
    // `buffer`, whose length is passed with it; `found` is set to `&entry` on success and to
    // null otherwise. `pw_dir` points into `buffer`, which outlives the copy taken below.
    unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        let status = libc::getpwuid_r(
            libc::geteuid(),
            &mut entry,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        );
        if status != 0 || found.is_null() || entry.pw_dir.is_null() {
            return None;
        }
        let dir = CStr::from_ptr(entry.pw_dir).to_bytes();
        (!dir.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(dir)))
    }
}

#[cfg(not(unix))]
pub fn users_home() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(of: &str) -> String {
        of.repeat(64)
    }

    #[test]
    fn only_a_missing_file_is_a_mac_that_was_never_joined() {
        let home = tempfile::tempdir().unwrap();
        let at = home.path().join("mac.json");
        assert_eq!(role_in(home.path()).unwrap(), None);
        assert_eq!(role_in(&home.path().join("no-folder")).unwrap(), None);

        let say = |text: &str| {
            std::fs::write(&at, text).unwrap();
            role_in(home.path())
        };
        let records =
            json!({"format":1,"role":"records","id":id("a"),"name":"Tower","macs":[],"new":1});
        assert_eq!(
            say(&records.to_string()).unwrap().unwrap(),
            MacName {
                id: id("a"),
                name: "Tower".to_string()
            }
        );
        let joined = json!({"format":1,"role":"joined","id":id("b"),"name":"Laptop",
            "records":{"id":id("a"),"name":"Tower"},"macs":[]});
        assert!(matches!(
            say(&joined.to_string()),
            Err(StoreError::JoinedMac { records_on }) if records_on == "Tower"
        ));

        for bad in [
            "".to_string(),
            "{".to_string(),
            "null".to_string(),
            json!({"format":2,"role":"records","id":id("a")}).to_string(),
            json!({"format":1,"role":"other","id":id("a")}).to_string(),
            json!({"format":1,"id":id("a")}).to_string(),
            json!({"format":1,"role":"joined","id":id("b")}).to_string(),
            json!({"format":1,"role":"records","id":"x"}).to_string(),
        ] {
            let refused = say(&bad);
            assert!(
                matches!(refused, Err(StoreError::UnknownRole { .. })),
                "{bad} gave {refused:?}"
            );
        }

        #[cfg(unix)]
        {
            std::fs::remove_file(&at).unwrap();
            std::os::unix::fs::symlink(home.path().join("nowhere"), &at).unwrap();
            assert!(role_in(home.path()).is_err(), "a link that leads nowhere");
            std::fs::remove_file(&at).unwrap();
        }
        std::fs::create_dir(&at).unwrap();
        assert!(role_in(home.path()).is_err(), "a folder");
    }

    #[test]
    fn an_id_is_64_lower_case_hexadecimal_characters_and_nothing_else() {
        assert!(is_mac_id(&id("a")) && is_mac_id(&id("0")));
        for wrong in [
            "x".to_string(),
            String::new(),
            "a".repeat(63),
            "a".repeat(65),
            id("A"),
            format!("{}g", "a".repeat(63)),
            format!("{} ", "a".repeat(63)),
        ] {
            assert!(!is_mac_id(&wrong), "{wrong:?}");
        }
    }

    #[test]
    fn a_name_cannot_press_a_key_and_a_mac_without_one_is_shown_by_its_id() {
        let named = |name: Value| MacName::read(&json!(id("a")), &name).unwrap().name;
        assert_eq!(named(json!("My\u{1b}\n Mac")), "My Mac");
        assert_eq!(named(json!("x".repeat(99))).len(), LONGEST_NAME);
        assert_eq!(named(Value::Null), "aaaaaaaa");
    }
}
