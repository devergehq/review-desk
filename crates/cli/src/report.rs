//! What a command has to say, in both the shapes the command line can print it.
//!
//! Every command builds one of these and returns it. Printing happens in one place, so
//! no command can accidentally write text to standard output in the middle of a JSON
//! document.

use serde_json::Value;

/// One command's answer.
#[derive(Debug)]
pub struct Report {
    document: Value,
    /// The document already as text, where its exact characters are the answer.
    raw: Option<String>,
    plain: String,
}

impl Report {
    /// An answer, as the JSON document and as the short line a person reads.
    pub fn new(document: Value, plain: impl Into<String>) -> Self {
        Report {
            document,
            raw: None,
            plain: plain.into(),
        }
    }

    /// An answer whose JSON is printed in the characters given: one document, already
    /// serialised, holding something that must come back byte for byte.
    pub fn raw(document: String, plain: impl Into<String>) -> Self {
        Report {
            document: Value::Null,
            raw: Some(document),
            plain: plain.into(),
        }
    }

    /// An answer that has already been given.
    ///
    /// `serve` prints where the server is before it starts serving, because a report
    /// printed when it returns would be printed when the server stopped. This is what it
    /// returns afterwards: printing a second document would break the promise that
    /// `--json` writes exactly one.
    pub fn silent() -> Self {
        Report {
            document: Value::Null,
            raw: None,
            plain: String::new(),
        }
    }

    /// The JSON document, for an answer that goes into a larger one.
    pub fn into_document(self) -> Value {
        self.document
    }

    /// Write this answer to standard output, in one shape or the other.
    pub fn print(&self, json: bool) {
        if self.document.is_null() && self.plain.is_empty() {
            return;
        }

        if json {
            match &self.raw {
                Some(raw) => println!("{raw}"),
                None => println!("{}", self.document),
            }
        } else if !self.plain.is_empty() {
            println!("{}", self.plain);
        }
    }
}
