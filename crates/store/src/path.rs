//! Where the database lives.
//!
//! Default `~/.review-desk/review-desk.db`, overridden by `REVIEW_DESK_DB`. Resolution
//! lives in the store crate because the database file is the store's business; the
//! binary asks rather than deciding for itself.
//!
//! In safe mode ([`crate::safe_mode`]) the default is refused, however it is named.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::error::{Result, StoreError};
use crate::safe_mode::safe_mode;

/// The environment variable that overrides the database location.
pub const DB_ENV_VAR: &str = "REVIEW_DESK_DB";

/// The directory the default database sits in, under the home directory.
const DEFAULT_DIR: &str = ".review-desk";

/// The default database file name.
const DEFAULT_FILE: &str = "review-desk.db";

/// The database path to use: `REVIEW_DESK_DB` if it is set and not empty, else the
/// default under the home directory. In safe mode there is no default to fall back on.
pub fn resolve_db_path() -> Result<PathBuf> {
    match std::env::var_os(DB_ENV_VAR) {
        Some(value) if !value.is_empty() => Ok(PathBuf::from(value)),
        _ if safe_mode() => Err(StoreError::SafeMode {
            why: format!("say which store to use, in {DB_ENV_VAR}"),
        }),
        _ => default_db_path(),
    }
}

/// `~/.review-desk/review-desk.db`, ignoring any override.
pub fn default_db_path() -> Result<PathBuf> {
    let home = home_dir().ok_or(StoreError::NoHome)?;
    Ok(PathBuf::from(home).join(DEFAULT_DIR).join(DEFAULT_FILE))
}

/// Whether `path` is the default store in this home folder, also by a link or another name for
/// it. `false` when it cannot be told.
pub fn is_store_of(home: &Path, path: &Path) -> bool {
    let its_store = home.join(DEFAULT_DIR).join(DEFAULT_FILE);
    same_file(path, &its_store) == Some(true)
}

/// In safe mode, refuse the default store. Called on every open, before anything is touched.
pub(crate) fn refuse_the_default_in_safe_mode(path: &Path) -> Result<()> {
    if !safe_mode() {
        return Ok(());
    }
    // SQLite reads `file:…` as an address with a path inside it, which nothing below would
    // recognise as the file it opens.
    if path.to_string_lossy().starts_with("file:") {
        return Err(StoreError::SafeMode {
            why: "name the store by its path, not by a file: address".to_string(),
        });
    }
    // Without a home directory in full this cannot tell which store is the real one.
    let default = default_db_path()
        .ok()
        .filter(|path| path.is_absolute() && path.to_str().is_some());
    let Some((default, folder)) = default.as_deref().and_then(|it| Some((it, it.parent()?))) else {
        return Err(StoreError::SafeMode {
            why: "HOME is not a full path, so this may be the real store".to_string(),
        });
    };
    let why = match (same_file(path, default), is_in(path, folder)) {
        (Some(false), Some(false)) => return Ok(()),
        (Some(true), _) => "is the real store, and a copy must not open it",
        (_, Some(true)) => "is in the real store's folder: keep the copy somewhere else",
        _ => "may lead to the real store: name the copy by a plain path",
    };
    Err(StoreError::SafeMode {
        why: format!("{} {why}", path.display()),
    })
}

/// A file's device and inode, which a second name for it shares and a replacement does not.
pub(crate) type FileId = (u64, u64);

#[cfg(unix)]
pub(crate) fn file_id(path: &Path) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    let file = std::fs::metadata(path).ok()?;
    Some((file.dev(), file.ino()))
}

#[cfg(not(unix))]
pub(crate) fn file_id(_path: &Path) -> Option<FileId> {
    None
}

/// Whether two paths are one file, or would be once made. `None` when it cannot be told,
/// **which is not a no**.
///
/// By device and inode, so that neither a link nor the second name a Mac has for one folder
/// (`/Users` and `/System/Volumes/Data/Users`) gets past.
fn same_file(one: &Path, other: &Path) -> Option<bool> {
    let (one, other) = (landing(one)?, landing(other)?);
    Some(one.id == other.id && one.to_be_made == other.to_be_made)
}

/// Whether a path is `folder` or anything inside it, or would be once made. `None` as above.
fn is_in(path: &Path, folder: &Path) -> Option<bool> {
    let (path, folder) = (landing(path)?, landing(folder)?);
    if !folder.to_be_made.is_empty() {
        return Some(path.id == folder.id && path.to_be_made.starts_with(&folder.to_be_made));
    }
    let there = std::fs::canonicalize(&path.there).ok()?;
    let on_the_way: Option<Vec<_>> = there.ancestors().map(file_id).collect();
    Some(on_the_way?.contains(&folder.id))
}

/// Where a path leads.
struct Landing {
    /// The deepest part of it that exists.
    there: PathBuf,
    id: FileId,
    /// The names still to be made in that, the first one first.
    to_be_made: Vec<String>,
}

/// The path with nothing in it but names and `..`.
#[cfg(unix)]
fn plainly(path: &Path) -> PathBuf {
    path.components().collect()
}

/// Follow a path to where it leads. `None` when it cannot be told.
#[cfg(unix)]
fn landing(path: &Path) -> Option<Landing> {
    let mut at = plainly(&std::path::absolute(path).ok()?);
    let mut to_be_made = Vec::new();
    // As many links as the system itself follows before giving up.
    let mut links = 32;
    loop {
        if let Some(id) = file_id(&at) {
            to_be_made.reverse();
            return Some(Landing {
                there: at,
                id,
                to_be_made,
            });
        }
        // A link to a file that is not there yet has to be followed by hand.
        if let Ok(target) = std::fs::read_link(&at) {
            links -= 1;
            if links == 0 {
                return None;
            }
            at = plainly(&at.parent()?.join(target));
            continue;
        }
        // There, but closed to this user: what it leads to cannot be told.
        if std::fs::symlink_metadata(&at).err()?.kind() != std::io::ErrorKind::NotFound {
            return None;
        }
        // No name here means `..` after a folder that is not there. Once that folder is
        // made, the path leads somewhere else.
        to_be_made.push(as_the_disk_reads_it(at.file_name()?.to_str()?));
        at.pop();
    }
}

#[cfg(not(unix))]
fn landing(_path: &Path) -> Option<Landing> {
    None
}

/// A Mac's disk takes `A` and `a` for one name, and also the long s (U+017F) for an `s` and
/// the Kelvin sign (U+212A) for a `k`. Only upper case and then lower case folds them all.
#[cfg(unix)]
fn as_the_disk_reads_it(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// The home directory, from `HOME` or, on Windows, `USERPROFILE`.
fn home_dir() -> Option<OsString> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// The Millryte rulebook's cases, and the letters of this default's own name.
    #[test]
    fn two_paths_to_one_file_are_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir(at("desk")).unwrap();
        symlink(at("desk"), at("folder")).unwrap();
        symlink("desk/desk.db", at("dangling")).unwrap();
        symlink("loop", at("loop")).unwrap();
        let real = at("desk/desk.db");

        for made in [false, true] {
            if made {
                std::fs::write(&real, "").unwrap();
                std::fs::hard_link(&real, at("hard")).unwrap();
                assert_eq!(same_file(&at("hard"), &real), Some(true));
            }
            for path in ["folder/desk.db", "dangling", "desk/../desk/desk.db"] {
                assert_eq!(same_file(&at(path), &real), Some(true), "{path}, {made}");
            }
            assert_eq!(same_file(&at("desk/other.db"), &real), Some(false));
            assert_eq!(same_file(&at("gone/../desk/desk.db"), &real), None);
            assert_eq!(same_file(&at("loop"), &real), None);
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_other_names_a_mac_has_for_a_file_are_that_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let real = home.join("desk/desk.db");
        let other_names = [
            home.join("DESK/desk.db"),
            home.join("de\u{17f}k/desk.db"),
            home.join("des\u{212a}/desk.db"),
            Path::new("/System/Volumes/Data").join(real.strip_prefix("/").unwrap()),
        ];
        // With nothing there, with the folder, and with the store.
        for step in 0..3 {
            match step {
                0 => {}
                1 => std::fs::create_dir(home.join("desk")).unwrap(),
                _ => std::fs::write(&real, "").unwrap(),
            }
            for name in &other_names {
                assert_eq!(same_file(name, &real), Some(true), "{name:?}, {step}");
            }
        }
    }
}
