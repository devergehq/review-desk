//! Notices to sessions through Millryte, each with an id of its own -- DEV-2001.
//!
//! Millryte types a notice once per id. So the id and the text are written down **before** the
//! notice is sent, and stay until the answer says what became of it. When the answer is lost,
//! the same id is asked about again, after a restart and after the records moved too.

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::entities::inbox::IN_PLAY;
use crate::entities::message::Handover;
use crate::error::{Result, StoreError};
use crate::model::string_enum;
use crate::write::Write;
use crate::Store;

string_enum! {
    /// What became of a notice.
    NoticeEnd as "ended" {
        /// The session has it.
        Delivered => "delivered",
        /// The session may have it, so that session is not sent this again.
        Unconfirmed => "unconfirmed",
        /// The session has ended, or its Mac is not joined any more. The message stays.
        Dropped => "dropped",
    }
}

/// A notice that is to be sent, or whose answer is not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub id: String,
    pub review_id: i64,
    pub message_seq: i64,
    pub mac: String,
    pub session_id: String,
    pub text: String,
}

const COLUMNS: &str = "id, review_id, message_seq, mac, session_id, text";

fn row_to_notice(row: &Row<'_>) -> rusqlite::Result<Notice> {
    Ok(Notice {
        id: row.get("id")?,
        review_id: row.get("review_id")?,
        message_seq: row.get("message_seq")?,
        mac: row.get("mac")?,
        session_id: row.get("session_id")?,
        text: row.get("text")?,
    })
}

impl Store {
    /// The notice to send for this question: a new one, or the one that is still open for its
    /// session, **which may be about another question**. Nothing else is sent to a session
    /// before that one has ended.
    pub fn notice_for(&self, question: &Handover, mac: &str, text: &str) -> Result<Notice> {
        let write = Write::begin(&self.conn)?;
        // Nobody needs the notice of a message that was read, of a session the review has not
        // any more, or of a review that has left the desk.
        self.conn.execute(
            &format!(
                "UPDATE notices SET ended = 'dropped'
              WHERE ended IS NULL AND mac = ?1 AND session_id = ?2
                AND (EXISTS (SELECT 1 FROM review_messages m
                              WHERE m.review_id = notices.review_id
                                AND m.seq = notices.message_seq AND m.read_at IS NOT NULL)
                     OR EXISTS (SELECT 1 FROM reviews v
                                 WHERE v.id = notices.review_id
                                   AND (v.session_id IS NOT notices.session_id
                                        OR NOT ({IN_PLAY}))))"
            ),
            params![mac, question.session_id],
        )?;
        let open = self
            .conn
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM notices
                      WHERE ended IS NULL AND mac = ?1 AND session_id = ?2"
                ),
                params![mac, question.session_id],
                row_to_notice,
            )
            .optional()?;
        let notice = match open {
            Some(open) => open,
            None => {
                let (review_id, seq) = (question.message.review_id, question.message.seq);
                // One question can need several: a session that has not read it is told again,
                // and a fresh session is told too.
                let before: i64 = self.conn.query_row(
                    "SELECT count(*) FROM notices WHERE review_id = ?1 AND message_seq = ?2",
                    params![review_id, seq],
                    |row| row.get(0),
                )?;
                // Random too: a store that was put back must not use an id again that a Mac
                // has seen, or that Mac would say "delivered" and type nothing.
                let random: String =
                    self.conn
                        .query_row("SELECT lower(hex(randomblob(4)))", [], |row| row.get(0))?;
                let notice = Notice {
                    id: format!("review-desk:{review_id}:{seq}:{}:{random}", before + 1),
                    review_id,
                    message_seq: seq,
                    mac: mac.to_string(),
                    session_id: question.session_id.clone(),
                    text: text.to_string(),
                };
                self.conn.execute(
                    &format!(
                        "INSERT INTO notices ({COLUMNS}, written_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
                    ),
                    params![
                        notice.id,
                        notice.review_id,
                        notice.message_seq,
                        notice.mac,
                        notice.session_id,
                        notice.text,
                        self.now()
                    ],
                )?;
                notice
            }
        };
        write.commit()?;
        Ok(notice)
    }

    /// Write what became of a notice. One that reached its session, or may have, also counts
    /// as a handover of its question.
    pub fn end_notice(&self, notice: &Notice, end: NoticeEnd) -> Result<()> {
        let write = Write::begin(&self.conn)?;
        let ended = self.conn.execute(
            "UPDATE notices SET ended = ?2 WHERE id = ?1 AND ended IS NULL",
            params![notice.id, end],
        )?;
        if ended == 1 && end != NoticeEnd::Dropped {
            self.record_handover(notice.review_id, notice.message_seq)?;
        }
        write.commit()?;
        Ok(())
    }
}
