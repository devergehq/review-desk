//! The lock Millryte's launcher holds for a command while it runs.
//!
//! An update that changes a store waits until every program holding `~/.millryte/lock` has
//! gone. The launcher passes the open file on in `MILLRYTE_LOCK_FD`, and a program started
//! from here that kept it — git's background tidying, say — would hold up every update. So it
//! is kept from every program but another of Millryte's own tools, which would otherwise wait
//! for a lock its own caller holds.
//!
//! With no `MILLRYTE_LOCK_FD`, or with one that is not the lock file, nothing here does
//! anything.

#[cfg(unix)]
use std::os::unix::process::CommandExt;

/// The number of the open lock file.
pub const LOCK_VARIABLE: &str = "MILLRYTE_LOCK_FD";

/// Where Millryte keeps its files, obeyed in safe mode only.
pub const HOME_VARIABLE: &str = "MILLRYTE_HOME";

/// Keep the lock from every program this one starts. Called once, before any is.
pub fn keep() {
    #[cfg(unix)]
    if let Some(fd) = held() {
        let _ = unix::close_on_exec(fd, true);
    }
}

/// Hand the lock to a command that is about to run another of Millryte's tools.
///
/// **In the child, after the fork**, so that no other program started at the same moment gets
/// it as well.
#[cfg(unix)]
pub fn hand_on(command: &mut impl CommandExt) {
    if let Some(fd) = held() {
        // SAFETY: `fcntl` is async-signal-safe, and the closure does nothing else.
        unsafe { command.pre_exec(move || unix::close_on_exec(fd, false)) };
    }
}

/// Millryte runs on a Mac.
#[cfg(not(unix))]
pub fn hand_on<T>(_command: &mut T) {}

/// The lock file's number, when what is open there really is the lock file.
#[cfg(unix)]
fn held() -> Option<i32> {
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;

    let fd: i32 = std::env::var(LOCK_VARIABLE).ok()?.parse().ok()?;
    let named = |variable| std::env::var_os(variable).filter(|value| !value.is_empty());
    let home = named(HOME_VARIABLE)
        .filter(|_| review_desk_store::safe_mode())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(named("HOME")?).join(".millryte")))?;
    let lock = std::fs::metadata(home.join("lock")).ok()?;
    (unix::file_at(fd)? == (lock.dev(), lock.ino())).then_some(fd)
}

/// The few calls on open files that the standard library does not have.
#[cfg(unix)]
pub(crate) mod unix {
    use std::io::{Error, Result};

    /// Set or clear close-on-exec.
    pub fn close_on_exec(fd: i32, on: bool) -> Result<()> {
        // SAFETY: these two calls take a number and touch no memory. A wrong one is EBADF.
        let set = unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            let wanted = if on {
                flags | libc::FD_CLOEXEC
            } else {
                flags & !libc::FD_CLOEXEC
            };
            flags >= 0 && libc::fcntl(fd, libc::F_SETFD, wanted) >= 0
        };
        set.then_some(()).ok_or_else(Error::last_os_error)
    }

    /// The device and inode of what is open at this number.
    // The two fields are narrower on macOS than on Linux.
    #[allow(clippy::unnecessary_cast)]
    pub fn file_at(fd: i32) -> Option<(u64, u64)> {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `fstat` fills the whole struct whenever it returns 0, and is given room.
        let stat = unsafe {
            if libc::fstat(fd, stat.as_mut_ptr()) != 0 {
                return None;
            }
            stat.assume_init()
        };
        Some((stat.st_dev as u64, stat.st_ino as u64))
    }
}
