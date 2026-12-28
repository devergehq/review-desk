//! The Macs that have called, and the one that rows without a Mac belong to.

use rusqlite::{params, OptionalExtension};

use crate::caller::Caller;
use crate::error::Result;
use crate::this_mac::MacName;
use crate::write::Write;
use crate::Store;

/// The id of the Mac that the session of review `v` is on, in SQL: the one stored with it, or
/// the one that rows without a Mac belong to. Null while no Mac was ever joined.
pub(crate) const SESSION_MAC: &str =
    "coalesce(v.session_mac, (SELECT id FROM macs WHERE has_unnamed_rows = 1))";

impl Store {
    /// The Mac a review's session is on. `None` for a review without a session, and while no
    /// Mac was ever joined.
    pub fn session_mac(&self, review_id: i64) -> Result<Option<MacName>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT m.id, m.name FROM reviews v JOIN macs m ON m.id = {SESSION_MAC}
                      WHERE v.id = ?1 AND v.session_id IS NOT NULL"
                ),
                params![review_id],
                |row| {
                    Ok(MacName {
                        id: row.get(0)?,
                        name: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// Keep the newest name of the calling Mac. The first that calls as the Mac with the
    /// records also becomes the one that rows without a Mac belong to, **for good**: no later
    /// call and no move of the records changes it.
    ///
    /// Asked at every call, so it takes the write lock only when there is something to write.
    pub fn note_mac(&self, caller: &Caller) -> Result<()> {
        let Some(mac) = &caller.mac else {
            return Ok(());
        };
        let known = self.mac_name(&mac.id)?.as_ref() == Some(&mac.name);
        if known && (!mac.here || self.old_rows_mac()?.is_some()) {
            return Ok(());
        }
        let write = Write::begin(&self.conn)?;
        self.conn.execute(
            "INSERT INTO macs (id, name, seen_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, seen_at = excluded.seen_at",
            params![mac.id, mac.name, self.now()],
        )?;
        if mac.here {
            self.conn.execute(
                "UPDATE macs SET has_unnamed_rows = 1
                  WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM macs WHERE has_unnamed_rows = 1)",
                params![mac.id],
            )?;
        }
        write.commit()?;
        Ok(())
    }

    /// The id of the Mac that rows without a Mac belong to, once one is known.
    pub fn old_rows_mac(&self) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM macs WHERE has_unnamed_rows = 1",
                [],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// The newest name seen for a Mac.
    pub fn mac_name(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT name FROM macs WHERE id = ?1", params![id], |row| {
                row.get(0)
            })
            .optional()?)
    }
}
