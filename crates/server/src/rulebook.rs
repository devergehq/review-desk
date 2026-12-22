//! Reading the rulebook, which is where the rules live.
//!
//! Rules apply to design, build, integration and review, so they belong to a tool of their
//! own rather than to this record. Review Desk shows them and raises them; the developer
//! decides them on the rulebook's own page, and nothing here can.
//!
//! It is reached by running its command, never by opening its database, and it is
//! **optional**: with no `rulebook` on the machine Review Desk answers from its own rules,
//! as it did before. A rulebook that is there and fails is a different thing, and is said:
//! an agent told "no rules" when the truth is "could not read them" would review without
//! them.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{json, Value};

use crate::lock;

/// Where the rulebook's page is, unless it was started on another port.
pub const PAGE: &str = "http://127.0.0.1:4778";

/// Names another `rulebook` command. Set to nothing, no rulebook is read.
pub const ENVIRONMENT: &str = "REVIEW_DESK_RULEBOOK";

/// Names the rulebook's own database. The rulebook reads it, not Review Desk.
const DATABASE: &str = "RULEBOOK_DB";

/// The rulebook on this machine, or none.
#[derive(Debug, Clone, Default)]
pub struct Rulebook {
    programs: Vec<OsString>,
}

impl Rulebook {
    /// No rulebook: Review Desk answers from its own rules.
    pub fn none() -> Self {
        Rulebook::default()
    }

    /// Whether the rulebook was told which database to use, rather than its own.
    pub fn has_a_copy() -> bool {
        std::env::var_os(DATABASE).is_some_and(|named| !named.is_empty())
    }

    /// The rulebook this command runs.
    pub fn at(program: impl Into<OsString>) -> Self {
        Rulebook {
            programs: vec![program.into()],
        }
    }

    /// The one this machine has: what [`ENVIRONMENT`] names, or `rulebook` on the path, or
    /// where `cargo install` puts it, which a server started outside a shell cannot see.
    ///
    /// In safe mode, none unless `RULEBOOK_DB` names a copy: without it the command would go
    /// for the real rulebook, and refuse.
    pub fn installed() -> Self {
        if review_desk_store::safe_mode() && !Rulebook::has_a_copy() {
            return Rulebook::none();
        }
        match std::env::var_os(ENVIRONMENT) {
            Some(named) if named.is_empty() => Rulebook::none(),
            Some(named) => Rulebook::at(named),
            None => {
                let mut programs = vec![OsString::from("rulebook")];
                if let Some(home) = std::env::var_os("HOME") {
                    programs.push(PathBuf::from(home).join(".cargo/bin/rulebook").into());
                }
                Rulebook { programs }
            }
        }
    }

    /// Run it. `Ok(None)` when there is no rulebook here; `Err` when there is and it failed.
    pub fn run(&self, arguments: &[&str]) -> Result<Option<Value>, String> {
        for program in &self.programs {
            let mut command = Command::new(program);
            command.arg("--json").args(arguments);
            // During an update it would wait for the lock, and the update for this process.
            lock::hand_on(&mut command);
            let output = match command.output() {
                Ok(output) => output,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(format!("the rulebook did not run: {error}")),
            };
            let answer: Value = serde_json::from_slice(&output.stdout).map_err(|_| {
                let said = String::from_utf8_lossy(&output.stderr);
                format!("the rulebook gave no answer: {}", said.trim())
            })?;
            return match answer["error"].as_str() {
                Some(error) => Err(error.to_string()),
                None => Ok(Some(answer)),
            };
        }
        Ok(None)
    }

    /// The rules the Rules screen shows, or null when there is no rulebook.
    pub fn page(&self, repo: Option<&str>) -> Value {
        let project = repo.map(|repo| format!("--project={repo}"));
        let mut arguments = vec!["list"];
        arguments.extend(project.as_deref());

        let (listed, problem) = match self.run(&arguments) {
            Ok(None) => return Value::Null,
            Ok(Some(answer)) => (answer, None),
            Err(problem) => (Value::Null, Some(problem)),
        };
        let at = |state: &str| -> Vec<Value> {
            rows(&listed["list"])
                .filter(|rule| rule["state"] == state)
                .map(|rule| {
                    json!({
                        "key": rule["key"],
                        "statement": rule["statement"],
                        "prevents": rule["prevents"],
                        "scope": rule["scope"],
                        "stages": rule["stages"],
                        "evidence": rows(&rule["evidence"]).count(),
                        "applied": rows(&rule["applied"]).count(),
                        "hindered": rows(&rule["hindered"]).count(),
                    })
                })
                .collect()
        };
        json!({
            "url": PAGE,
            "problem": problem,
            "proposed": at("proposed"),
            "active": at("active"),
        })
    }
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
