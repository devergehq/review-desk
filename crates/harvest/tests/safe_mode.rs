//! The one GitHub write refuses in safe mode by itself, whatever called it — DEV-1643.
//!
//! In a file of its own, with one test, because safe mode is read from the environment of the
//! whole process.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use review_desk_harvest::{gh::Gh, HarvestError};

#[test]
fn nothing_is_posted_in_safe_mode() {
    let dir = tempfile::tempdir().unwrap();
    let (gh, ran) = (dir.path().join("gh"), dir.path().join("ran"));
    std::fs::write(
        &gh,
        format!("#!/bin/sh\ntouch {}\necho '{{\"id\": 1}}'\n", ran.display()),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let post = || Gh::with_program(&gh).post_review("acme/portal", 7, "{}", i64::MAX);

    post().expect("it posts outside safe mode");
    assert!(ran.exists());
    std::fs::remove_file(&ran).unwrap();

    std::env::set_var("MILLRYTE_SAFE_MODE", "1");
    let refused = post().unwrap_err();
    assert!(matches!(refused, HarvestError::SafeMode), "{refused:?}");
    assert!(refused.to_string().starts_with("safe mode: "), "{refused}");
    assert!(!ran.exists(), "gh was run");
}
