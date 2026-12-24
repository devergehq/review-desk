//! One write, which may be part of a larger one.
//!
//! Every function that changes the record opens its own transaction. A tool call may hold a
//! list of changes that land together or not at all, so the same functions also have to work
//! inside a transaction that is already open. SQLite refuses a second `BEGIN`; a savepoint is
//! its way to nest.

use std::ops::Deref;

use rusqlite::Connection;

/// An open write. Dropped without [`Write::commit`], it takes back what was done in it.
#[derive(Debug)]
pub(crate) struct Write<'a> {
    conn: &'a Connection,
    /// Whether this is part of a write that was open already.
    nested: bool,
    open: bool,
}

impl<'a> Write<'a> {
    /// Take the write lock, or join the write that holds it.
    ///
    /// IMMEDIATE, because SQLite does not let a read lock become a write lock while another
    /// writer waits: it fails at once instead of waiting.
    pub(crate) fn begin(conn: &'a Connection) -> rusqlite::Result<Self> {
        let nested = !conn.is_autocommit();
        conn.execute_batch(if nested {
            "SAVEPOINT part"
        } else {
            "BEGIN IMMEDIATE"
        })?;
        Ok(Write {
            conn,
            nested,
            open: true,
        })
    }

    /// Keep what was done. Inside a larger write, that one still decides.
    pub(crate) fn commit(mut self) -> rusqlite::Result<()> {
        self.conn.execute_batch(if self.nested {
            "RELEASE part"
        } else {
            "COMMIT"
        })?;
        self.open = false;
        Ok(())
    }
}

impl Deref for Write<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.conn
    }
}

impl Drop for Write<'_> {
    fn drop(&mut self) {
        if self.open {
            let _ = self.conn.execute_batch(if self.nested {
                "ROLLBACK TO part; RELEASE part"
            } else {
                "ROLLBACK"
            });
        }
    }
}
