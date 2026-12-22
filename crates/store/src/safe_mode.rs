//! Safe mode: a trial or development copy that must not act outside itself.
//!
//! `MILLRYTE_SAFE_MODE` in the environment, so that everything this program starts is in it
//! too. Any value but empty and `0` turns it on, and it applies to every command. It is in
//! this crate because every other one depends on it.
//!
//! What each part of Review Desk does in it is decided where that thing is done — the store
//! in [`crate::path`], Allele in `crates/server/src/allele.rs`, GitHub in
//! `crates/harvest/src/gh.rs` and `crates/cli/src/assets.rs` — so that a caller added later
//! cannot get past it.

/// The variable that turns it on.
pub const SAFE_MODE_ENV_VAR: &str = "MILLRYTE_SAFE_MODE";

/// Whether this process is in safe mode.
pub fn safe_mode() -> bool {
    std::env::var_os(SAFE_MODE_ENV_VAR).is_some_and(|value| !value.is_empty() && value != "0")
}
