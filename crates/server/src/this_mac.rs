//! Whether this server is still on the Mac with the records -- DEV-2001.
//!
//! The role of a Mac can change while a server runs. **Whatever writes to the store or tells a
//! session something asks here first**: every request, and the threads that hand questions over.

use review_desk_store::{MacFile, MacName};

use crate::error::ApiError;

/// This Mac as it was when the server started, and where to read what it is now.
#[derive(Debug, Clone, Default)]
pub struct ThisMac {
    file: MacFile,
    started_for: Option<MacName>,
    joined: bool,
}

impl ThisMac {
    /// `started_for` is the Mac in the app's start line. `joined` is whether Macs were joined
    /// at the start, which decided who is asked about sessions.
    pub fn new(file: MacFile, started_for: Option<MacName>, joined: bool) -> Self {
        ThisMac {
            file,
            started_for,
            joined,
        }
    }

    /// The Mac with the records, which is this one, or `None` when it was never joined.
    /// Refused on any other: a store there would split the records.
    pub fn records_mac(&self) -> Result<Option<MacName>, ApiError> {
        if review_desk_store::safe_mode() {
            // A copy on trial, which reads no `mac.json` and runs on any Mac.
            return Ok(self.started_for.clone());
        }
        let found = self
            .file
            .read()
            .map_err(|error| ApiError::wrong_mac(error.to_string()))?;
        match &self.started_for {
            Some(mac) if found.as_ref().map(|found| &found.id) != Some(&mac.id) => {
                Err(ApiError::wrong_mac(
                    "Review Desk was started for another Mac than ~/.millryte/mac.json names, so \
                     nothing is answered until the Millryte app starts it again",
                ))
            }
            // Who is asked about sessions was chosen at the start. Allele here would say of a
            // session on another Mac that it is gone.
            _ if found.is_some() != self.joined => Err(ApiError::wrong_mac(
                "Macs were joined, or separated, since Review Desk was started, so nothing is \
                 answered until it is started again",
            )),
            _ => Ok(found),
        }
    }
}
