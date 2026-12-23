//! A server a test started ends when the test program is gone — DEV-1697.
//!
//! A test stops its servers itself, but a test program that is terminated or killed never gets
//! that far, and its servers ran on for hours.
//!
//! **Only a test build has this.** The two features that compile it are refused in a release
//! build, and an ordinary debug build has neither: a server a person started must never end
//! because the shell that started it did. A test build needs telling as well, so one started
//! by hand stays up too.

use std::os::unix::process::parent_id;
use std::time::Duration;

/// The process id of the test program that starts this server.
const VARIABLE: &str = "REVIEW_DESK_ENDS_WITH";

/// End this process soon after the test program named in the environment has ended.
///
/// The parent is compared with the id the test gave, not with the parent found here: the test
/// program may be gone before this line runs.
pub fn watch() {
    let Some(named) = std::env::var_os(VARIABLE) else {
        return;
    };
    let program: u32 = named
        .to_str()
        .and_then(|id| id.parse().ok())
        .unwrap_or_else(|| panic!("{VARIABLE} is a process id, not {named:?}"));

    std::thread::spawn(move || {
        while parent_id() == program {
            std::thread::sleep(Duration::from_millis(250));
        }
        // Nothing is printed: whoever read it is gone.
        std::process::exit(0);
    });
}
