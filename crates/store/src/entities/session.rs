//! What a review's session may write, whether it calls a command or a tool.
//!
//! Each function here is one the record has anyway, with the rules that hold for a session and
//! not for the developer's own page:
//!
//! - **A finding the developer has decided on is theirs** (DEV-1755). A session does not move
//!   it, say what became of it, change its evidence, leave it out of the draft or replace the
//!   words they wrote for it.
//! - **A call that is made again records nothing twice** (DEV-1708). A session that never got
//!   its answer calls again with the same words, so the words are what is compared.
//!
//! None of these signs anything off.

use rusqlite::{params, OptionalExtension};

use crate::entities::decision::DEVELOPER_DECISIONS;
use crate::entities::shown::{brief_hash, sha256_hex};
use crate::error::{Result, StoreError};
use crate::model::{
    Actor, Brief, DecidedBy, Disposition, Draft, Finding, FindingCarry, NewBrief, NewDraft,
    NewFinding, ReviewLayerName, ReviewMessage,
};
use crate::write::Write;
use crate::Store;

/// A session's answer: prose, or one JSON object in the shape of the answer contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionReply<'a> {
    Prose(&'a str),
    Contract(&'a str),
}

impl Store {
    /// Do several writes as one: all of them land, or none.
    pub fn all_or_nothing<T, E: From<StoreError>>(
        &self,
        work: impl FnOnce() -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let whole = Write::begin(&self.conn).map_err(StoreError::from)?;
        let done = work()?;
        whole.commit().map_err(StoreError::from)?;
        Ok(done)
    }

    /// What the developer decided on this finding in this round, in a word, or `None`.
    ///
    /// Three traces, because a decision can leave any of them: the outcome it is recorded as,
    /// a round status they set, and a finding they added themselves.
    pub fn developer_decided(&self, review_id: i64, seq: i64) -> Result<Option<String>> {
        let finding = self.get_finding(review_id, seq)?;
        let decided = self
            .list_outcomes(review_id)?
            .into_iter()
            .rfind(|outcome| {
                outcome.finding_seq == seq
                    && outcome.actor == Actor::Developer
                    && DEVELOPER_DECISIONS.contains(&outcome.kind)
            })
            .map(|outcome| outcome.kind.to_string());
        Ok(decided.or_else(|| {
            if finding.round_status_by == Some(DecidedBy::Developer) {
                Some(finding.round_status.to_string())
            } else {
                finding.prompted_by.map(|_| "added".to_string())
            }
        }))
    }

    fn refuse_if_decided(&self, review_id: i64, seq: i64, act: &'static str) -> Result<()> {
        match self.developer_decided(review_id, seq)? {
            Some(decision) => Err(StoreError::DeveloperDecided {
                review_id,
                seq,
                decision,
                act,
            }),
            None => Ok(()),
        }
    }

    /// [`Store::add_finding`], once. `false` when this finding was already added in this round.
    ///
    /// What is compared is what was given then, not what the finding says now: the developer
    /// may have regraded it since.
    pub fn add_finding_once(&self, review_id: i64, new: NewFinding) -> Result<(Finding, bool)> {
        let given = serde_json::to_vec(&new).map_err(|error| StoreError::InvalidValue {
            field: "finding",
            value: error.to_string(),
            expected: "a finding that can be written as JSON".to_string(),
        })?;
        let given = sha256_hex(&given);

        let write = Write::begin(&self.conn)?;
        let there: Option<i64> = self
            .conn
            .query_row(
                "SELECT seq FROM findings WHERE review_id = ?1 AND given_sha256 = ?2",
                params![review_id, given],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(seq) = there {
            return Ok((self.get_finding(review_id, seq)?, false));
        }
        let finding = self.add_finding(review_id, new)?;
        self.conn.execute(
            "UPDATE findings SET given_sha256 = ?3 WHERE review_id = ?1 AND seq = ?2",
            params![review_id, finding.seq, given],
        )?;
        write.commit()?;
        Ok((finding, true))
    }

    /// [`Store::set_finding_disposition`], for a finding the developer has not decided on.
    pub fn move_finding_from_session(
        &self,
        review_id: i64,
        seq: i64,
        disposition: Disposition,
        reason: Option<String>,
    ) -> Result<Finding> {
        let write = Write::begin(&self.conn)?;
        self.refuse_if_decided(review_id, seq, "move it")?;
        let moved = self.set_finding_disposition(review_id, seq, disposition, reason)?;
        write.commit()?;
        Ok(moved)
    }

    /// [`Store::set_finding_round_status`], for a finding the developer has not decided on.
    pub fn finding_became_from_session(
        &self,
        review_id: i64,
        seq: i64,
        carry: &FindingCarry,
    ) -> Result<Finding> {
        let write = Write::begin(&self.conn)?;
        self.refuse_if_decided(review_id, seq, "say what became of it in this round")?;
        let changed = self.set_finding_round_status(review_id, seq, carry)?;
        write.commit()?;
        Ok(changed)
    }

    /// [`Store::carry_finding`], unless the developer has decided on it in the later round.
    ///
    /// A decision in the earlier round does not stop it: a new round asks again.
    pub fn carry_finding_from_session(
        &self,
        from_review_id: i64,
        into_review_id: i64,
        seq: i64,
        carry: &FindingCarry,
    ) -> Result<Finding> {
        let write = Write::begin(&self.conn)?;
        if self.find_finding(into_review_id, seq)?.is_some() {
            self.refuse_if_decided(into_review_id, seq, "carry it into this round again")?;
        }
        let carried = self.carry_finding(from_review_id, into_review_id, seq, carry)?;
        write.commit()?;
        Ok(carried)
    }

    /// [`Store::set_finding_evidence_ids`], for a finding the developer has not decided on.
    pub fn cite_evidence_from_session(
        &self,
        review_id: i64,
        seq: i64,
        ids: &[String],
    ) -> Result<Finding> {
        let write = Write::begin(&self.conn)?;
        self.refuse_if_decided(review_id, seq, "change its evidence")?;
        let changed = self.set_finding_evidence_ids(review_id, seq, ids)?;
        write.commit()?;
        Ok(changed)
    }

    /// [`Store::put_brief`], which changes nothing when the brief already says this.
    ///
    /// A new text takes the developer's confirmation off, and has to. The same text sent again
    /// must not: they may have confirmed it in between.
    pub fn put_brief_from_session(&self, review_id: i64, new: NewBrief) -> Result<Brief> {
        let write = Write::begin(&self.conn)?;
        let held = self.find_brief(review_id)?;
        let written = self.put_brief(review_id, new)?;
        let said = |brief: &Brief| {
            brief_hash(&Brief {
                updated_at: 0,
                ..brief.clone()
            })
        };
        match held {
            // Not committed, so the write is taken back.
            Some(held) if said(&held) == said(&written) => Ok(held),
            _ => {
                write.commit()?;
                Ok(written)
            }
        }
    }

    /// [`Store::put_draft`], which keeps what the developer decided on the draft there is.
    ///
    /// A finding they kept stays in it, and the words they wrote for one stay as they are.
    pub fn put_draft_from_session(&self, review_id: i64, new: NewDraft) -> Result<Draft> {
        let write = Write::begin(&self.conn)?;
        for block in self.draft_sections(review_id)? {
            let Some(seq) = block.finding_seq.filter(|_| block.posted) else {
                continue;
            };
            let Some(decision) = self.developer_decided(review_id, seq)? else {
                continue;
            };
            let given = new
                .sections
                .iter()
                .flatten()
                .find(|section| section.finding_seq == Some(seq));
            let act = match given {
                None => "leave it out of the draft",
                Some(given)
                    if block.rewritten()
                        && (given.title != block.title || given.text != block.text) =>
                {
                    "replace the title or text they wrote for it"
                }
                Some(_) => continue,
            };
            return Err(StoreError::DeveloperDecided {
                review_id,
                seq,
                decision,
                act,
            });
        }
        let draft = self.put_draft(review_id, new)?;
        write.commit()?;
        Ok(draft)
    }

    /// A session's reply, once. `false` when this very reply is there already.
    ///
    /// One that names no message is a repeat only while nothing was said after it. "Done."
    /// can be said twice, about two things.
    pub fn reply_once(
        &self,
        review_id: i64,
        step: ReviewLayerName,
        reply: SessionReply<'_>,
        in_reply_to: Option<i64>,
    ) -> Result<(ReviewMessage, bool)> {
        let (body, contract) = match reply {
            SessionReply::Prose(body) => (body, false),
            SessionReply::Contract(body) => (body, true),
        };
        let write = Write::begin(&self.conn)?;
        let there: Option<i64> = self.conn.query_row(
            "SELECT MAX(seq) FROM review_messages
                  WHERE review_id = ?1 AND author = 'session' AND step = ?2 AND body = ?3
                    AND in_reply_to IS ?4 AND (answer IS NOT NULL) = ?5
                    AND (?4 IS NOT NULL
                         OR seq = (SELECT MAX(seq) FROM review_messages WHERE review_id = ?1))",
            params![review_id, step, body.trim(), in_reply_to, contract],
            |row| row.get(0),
        )?;
        if let Some(seq) = there {
            return Ok((self.message(review_id, seq)?, false));
        }
        let written = match reply {
            SessionReply::Prose(body) => {
                self.reply_from_session(review_id, step, body, in_reply_to)?
            }
            SessionReply::Contract(body) => {
                self.answer_from_session(review_id, step, body, in_reply_to)?
            }
        };
        write.commit()?;
        Ok((written, true))
    }
}
