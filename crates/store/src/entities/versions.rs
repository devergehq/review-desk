//! Every version of a draft, and what the developer changed in it by hand (DEV-1776).
//!
//! **Nothing that was in a draft is overwritten without a copy.** Everything that changes a
//! draft ends in [`super::composition::recompose`], and that records what it made here, as the
//! next version. So the newest version is the draft as it is, and the ones before it are what
//! it was.
//!
//! **What the developer typed stays in the draft, too.** When they save the editor, the lines
//! they added and removed are kept beside the draft. A session that writes the draft again has
//! to name the version it read and to have taken those lines in. That lasts until the
//! developer sends the draft back: then the session is asked to change it, and their words may
//! change with it, except in a finding they rewrote ([`Store::left_after_a_send_back`]).
//! [`check`] is the one place that decides whether a draft has taken them in.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::error::{Result, StoreError};
use crate::model::{
    differs, Actor, DecidedBy, Draft, DraftSection, DraftSectionKind, DraftStatus, DraftWriter,
    NewDraft, NewDraftSection, OutcomeKind, Severity, Timestamp,
};
use crate::write::Write;
use crate::{same_commit, Store};

/// One version of a draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DraftVersion {
    pub review_id: i64,
    /// From 1 within the review.
    pub version: i64,
    pub body: String,
    /// The blocks, because the text of a finding that sits on a line is not in the body.
    pub sections: Vec<KeptSection>,
    /// `None` for the one that was there when versions began to be kept.
    pub written_by: Option<DraftWriter>,
    pub written_at: Timestamp,
}

/// A block as a version keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptSection {
    pub kind: DraftSectionKind,
    pub finding_seq: Option<i64>,
    pub title: Option<String>,
    pub text: String,
    pub agent_title: Option<String>,
    pub agent_text: String,
    /// Whether it was in what the draft posted. A finding that is held back or cut keeps its
    /// block.
    pub posted: bool,
}

/// What the developer changed in the draft by hand, and a new draft has to respect.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftEdit {
    /// The version that is their text.
    pub version: i64,
    /// Lines they wrote, as they wrote them.
    pub added: Vec<String>,
    /// Lines they took out.
    pub removed: Vec<String>,
    /// Findings they took out of the text.
    pub findings_removed: Vec<i64>,
    /// Findings they had decided on that were in the draft, and stay in it.
    pub findings_kept: Vec<i64>,
    /// Findings they took out with the page's buttons since. Only in the record:
    /// [`Store::draft_edit`] has worked them in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) findings_out: Vec<i64>,
    /// Whether they put lines in another order. A session has to have read it; the order itself
    /// is not asked for, because Review Desk orders the findings.
    #[serde(default)]
    pub moved: bool,
    /// The version a session wrote while the developer was typing this one.
    #[serde(default)]
    pub meanwhile: Option<i64>,
}

/// What the page says above the draft about whose text it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftStory {
    /// The developer's text is the draft.
    Edited,
    /// An earlier version, which the developer brought back, is the draft.
    BroughtBack,
    /// A session wrote it again and took their changes in.
    ChangesTakenIn,
    /// A session wrote it again, and something the developer changed is not in the draft now.
    ChangesPartlyTakenIn,
    /// A session wrote it again after they sent it back.
    RewrittenAfterSendBack,
}

/// Every version of a draft, and what became of what the developer typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DraftHistory {
    /// Oldest first. The last one is the draft as it is.
    pub versions: Vec<DraftVersion>,
    /// `None` when the developer never edited the draft.
    pub story: Option<DraftStory>,
    /// When the version that `story` is about was written.
    pub at: Option<Timestamp>,
    /// The version a session wrote while the developer typed the draft that is there now.
    pub meanwhile: Option<i64>,
    /// What bringing an earlier version back would undo, by version and finding.
    pub changed_since: Vec<ChangedSince>,
}

/// A finding that an earlier version still has in its text the way it was then.
///
/// Only a version that is one text can say so, as the editor saves it: a version with blocks is
/// composed again from the findings as they are now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangedSince {
    pub version: i64,
    pub finding_seq: i64,
    pub change: FindingChange,
}

/// What happened to a finding after a version was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FindingChange {
    /// It does not post any more. `by_developer` only when the record says that it was them.
    TakenOut { by_developer: bool },
    /// The developer gave it another grade.
    Regraded { was: Severity, now: Severity },
}

impl DraftEdit {
    fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.findings_removed.is_empty()
            && self.findings_kept.is_empty()
            && !self.moved
    }
}

/// A draft a session wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenDraft {
    pub draft: Draft,
    /// Lines the developer had removed that are in the draft again and were let through,
    /// because Review Desk writes such lines itself or they are too short to be sure of.
    pub came_back: Vec<String>,
    /// Lines the developer had changed that are not in the draft, because Review Desk writes
    /// them itself: a heading with another grade, or a row of the index.
    pub not_in: Vec<String>,
}

/// The blocks of a draft as JSON. Migration 34 spells the same expression.
const BLOCKS: &str = "(SELECT json_group_array(json_object(
        'kind', kind, 'finding_seq', finding_seq, 'title', title, 'text', text,
        'agent_title', agent_title, 'agent_text', agent_text,
        'posted', json(CASE WHEN kind = 'prose' OR (disposition = 'in_draft'
                                 AND round_status IN ('new', 'still_open'))
                            THEN 'true' ELSE 'false' END)))
   FROM (SELECT s.*, f.disposition, f.round_status
           FROM draft_sections s
           LEFT JOIN findings f ON f.review_id = s.review_id AND f.seq = s.finding_seq
          WHERE s.review_id = d.review_id ORDER BY s.position))";

/// Record the draft as it is now as its next version, unless it is the newest one already.
pub(crate) fn record(
    tx: &Connection,
    review_id: i64,
    by: DraftWriter,
    at: Timestamp,
) -> Result<()> {
    tx.execute(
        &format!(
            "INSERT INTO draft_versions (review_id, version, body, sections, written_by, written_at)
             SELECT now.review_id, COALESCE(last.version, 0) + 1, now.body, now.sections, ?2, ?3
               FROM (SELECT d.review_id, d.body, {BLOCKS} AS sections
                       FROM drafts d WHERE d.review_id = ?1) now
               LEFT JOIN draft_versions last
                 ON last.review_id = now.review_id
                AND last.version = (SELECT MAX(version) FROM draft_versions WHERE review_id = ?1)
              WHERE last.body IS NOT now.body OR last.sections IS NOT now.sections"
        ),
        params![review_id, by, at],
    )?;
    Ok(())
}

impl Store {
    /// Every version of the review's draft, oldest first. The last one is the draft as it is.
    pub fn draft_versions(&self, review_id: i64) -> Result<Vec<DraftVersion>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM draft_versions WHERE review_id = ?1 ORDER BY version")?;
        let found = statement
            .query_map(params![review_id], row_to_version)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(found)
    }

    /// One version of the review's draft.
    pub fn draft_version(&self, review_id: i64, version: i64) -> Result<DraftVersion> {
        self.conn
            .query_row(
                "SELECT * FROM draft_versions WHERE review_id = ?1 AND version = ?2",
                params![review_id, version],
                row_to_version,
            )
            .optional()?
            .ok_or(StoreError::NotFound {
                entity: "draft version",
                id: format!("{version} of review {review_id}"),
            })
    }

    /// The number of the draft as it is now, or `None` when there is no draft.
    fn newest_draft_version(&self, review_id: i64) -> Result<Option<i64>> {
        Ok(self.conn.query_row(
            "SELECT MAX(version) FROM draft_versions WHERE review_id = ?1",
            params![review_id],
            |row| row.get(0),
        )?)
    }

    /// Which version this draft is, or `None` when it is none that was kept.
    ///
    /// Found by its text, not taken as the newest: a session may have written since `draft` was
    /// read, and a page that showed one text with the other's number would lose track of what
    /// the developer changed.
    pub fn version_of(&self, draft: &Draft) -> Result<Option<i64>> {
        Ok(self.conn.query_row(
            "SELECT MAX(version) FROM draft_versions WHERE review_id = ?1 AND body = ?2",
            params![draft.review_id, draft.body],
            |row| row.get(0),
        )?)
    }

    /// What the developer changed in the draft by hand and a new draft has to respect.
    ///
    /// What they decided about a finding since is newer than what they typed, so it counts:
    /// the words of a finding they cut are not asked for, and of one they rewrote the new ones
    /// are. That is worked out here each time and not taken out of the record, so raising the
    /// finding again brings its words back.
    pub fn draft_edit(&self, review_id: i64) -> Result<Option<DraftEdit>> {
        self.edit_since(review_id, true)
    }

    /// [`Store::draft_edit`], with or without the words of findings that left the draft.
    ///
    /// A session is not asked for those. The page says that they are gone all the same.
    fn edit_since(&self, review_id: i64, without_gone: bool) -> Result<Option<DraftEdit>> {
        let Some(mut edit) = self.held_edit(review_id)? else {
            return Ok(None);
        };
        let versions = self.draft_versions(review_id)?;
        let Some(typed) = versions.iter().find(|one| one.version == edit.version) else {
            return Ok(Some(edit));
        };

        // Only what they took out themselves. A session can hold a finding back after it moved
        // their words elsewhere, and those are still asked for.
        let mut settled = BTreeSet::new();
        for seq in std::mem::take(&mut edit.findings_out) {
            if without_gone && !self.get_finding(review_id, seq)?.is_posted() {
                settled.insert(seq);
            }
        }
        for block in self.draft_sections(review_id)? {
            let Some(seq) = block.finding_seq.filter(|_| block.posted) else {
                continue;
            };
            let again = edit.findings_removed.contains(&seq);
            edit.findings_removed.retain(|gone| *gone != seq);
            if block.rewritten() {
                settled.insert(seq);
            }
            if block.rewritten() || again {
                let newest = lines(&block.text);
                replace(&mut edit.removed, &newest, Vec::new());
            }
        }

        let elsewhere = split(&typed.body, &typed.sections, &settled).outside;
        let mut theirs: BTreeSet<String> = versions
            .iter()
            .filter(|one| one.version <= edit.version)
            .flat_map(|one| split(&one.body, &one.sections, &settled).inside)
            .collect();
        // A paragraph under a heading they put into a finding may be the finding's or not. The
        // block that was last in the draft says which.
        for seq in &settled {
            let last = versions.iter().rev().find_map(|one| {
                one.sections
                    .iter()
                    .find(|block| block.posted && block.finding_seq == Some(*seq))
            });
            theirs.extend(
                last.iter()
                    .flat_map(|block| {
                        lines(&block.text)
                            .into_iter()
                            .chain(lines(&block.agent_text))
                    })
                    .map(|line| same(&line)),
            );
        }
        edit.added.retain(|line| {
            let line = same(line);
            !theirs.contains(&line) || elsewhere.contains(&line)
        });
        Ok(Some(edit).filter(|edit| !edit.is_empty()))
    }

    /// Whether taking this finding out of the draft takes out something the developer typed.
    pub(crate) fn has_their_words(&self, review_id: i64, seq: i64) -> Result<bool> {
        let Some(draft) = self.find_draft(review_id)? else {
            return Ok(false);
        };
        // After a send-back the draft is the session's to change.
        if !draft.status.is_writable() || draft.status == DraftStatus::SentBack {
            return Ok(false);
        }
        let Some(edit) = self.draft_edit(review_id)? else {
            return Ok(false);
        };
        let blocks: Vec<KeptSection> = self
            .draft_sections(review_id)?
            .into_iter()
            .map(KeptSection::from)
            .collect();
        let found = split(&draft.body, &blocks, &BTreeSet::from([seq]));
        Ok(edit
            .added
            .iter()
            .map(|line| same(line))
            .any(|line| found.inside.contains(&line) && !found.outside.contains(&line)))
    }

    /// Remember that the developer took a finding out of the draft, or that it is in it again.
    ///
    /// Called with every change to whether a finding posts, in its transaction. `by` is what
    /// tells the developer's own move from a session's: nothing else in the record does.
    pub(crate) fn finding_moved(&self, review_id: i64, seq: i64, by: DecidedBy) -> Result<()> {
        let Some(mut edit) = self.held_edit(review_id)? else {
            return Ok(());
        };
        if self.get_finding(review_id, seq)?.is_posted() {
            edit.findings_out.retain(|gone| *gone != seq);
        } else if by == DecidedBy::Developer && !edit.findings_out.contains(&seq) {
            edit.findings_out.push(seq);
        }
        self.keep_edit(review_id, Some(&edit))
    }

    /// The edit as it was recorded.
    fn held_edit(&self, review_id: i64) -> Result<Option<DraftEdit>> {
        let held: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT user_edit FROM drafts WHERE review_id = ?1",
                params![review_id],
                |row| row.get(0),
            )
            .optional()?;
        held.flatten()
            .map(|text| {
                // Refused rather than taken for "no edit": that would let their words go.
                serde_json::from_str(&text).map_err(|error| StoreError::InvalidValue {
                    field: "user_edit",
                    value: error.to_string(),
                    expected: "the developer's edit of this draft, as Review Desk wrote it"
                        .to_string(),
                })
            })
            .transpose()
    }

    fn keep_edit(&self, review_id: i64, edit: Option<&DraftEdit>) -> Result<()> {
        let text = edit
            .filter(|edit| !edit.is_empty())
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| StoreError::InvalidValue {
                field: "user_edit",
                value: error.to_string(),
                expected: "an edit that can be written as JSON".to_string(),
            })?;
        self.conn.execute(
            "UPDATE drafts SET user_edit = ?2 WHERE review_id = ?1",
            params![review_id, text],
        )?;
        Ok(())
    }

    /// Save the draft as the developer edited it on the page.
    ///
    /// `started_from` is the version that was in the editor when they began. A session may have
    /// written the draft since: their text is saved all the same, the session's stays as a
    /// version, and what they changed is judged against the text they had in front of them.
    pub fn save_edited_draft(
        &self,
        review_id: i64,
        new: NewDraft,
        started_from: Option<i64>,
    ) -> Result<Draft> {
        let write = Write::begin(&self.conn)?;
        let held = self.get_draft(review_id)?;
        let from = match started_from.or(self.newest_draft_version(review_id)?) {
            Some(version) => self.draft_version(review_id, version)?.body,
            None => held.body.clone(),
        };
        let blocks = self.draft_sections(review_id)?;
        let mut edit = self.edit_so_far(&held)?;
        let in_blocks = new.sections.is_some();
        edit.moved |= moved(&from, &new.body);
        let meanwhile = self.conn.query_row(
            "SELECT MAX(version) FROM draft_versions
                  WHERE review_id = ?1 AND version > ?2 AND written_by = ?3",
            params![review_id, started_from, DraftWriter::Session],
            |row| row.get(0),
        )?;
        let draft = self.write_draft(review_id, new, DraftWriter::Developer, None)?;

        let before = (lines(&from), headed(&from));
        let now = (lines(&draft.body), headed(&draft.body));
        self.note_edit(review_id, edit, before, now, &blocks, in_blocks, meanwhile)?;
        write.commit()?;
        Ok(draft)
    }

    /// Make an earlier version the draft again: the developer's act, and nobody else's.
    ///
    /// The draft that was there stays as a version, and so does the one brought back. What it
    /// changes counts as the developer's edit, so a session has to respect it like one they
    /// typed. In a version with blocks, a finding that was cut since does not post. A version that
    /// is one text comes back as it was, and [`DraftHistory::changed_since`] says beforehand which
    /// findings that concerns.
    pub fn bring_back_draft(&self, review_id: i64, version: i64) -> Result<Draft> {
        let write = Write::begin(&self.conn)?;
        let held = self.get_draft(review_id)?;
        let back = self.draft_version(review_id, version)?;
        if self.newest_draft_version(review_id)? == Some(version) {
            return Err(StoreError::InvalidValue {
                field: "version",
                value: version.to_string(),
                expected: "an earlier version: this one is the draft as it is".to_string(),
            });
        }
        let blocks = self.draft_sections(review_id)?;
        let mut edit = self.edit_so_far(&held)?;
        let new = NewDraft {
            body: back.body.clone(),
            status: match held.status {
                DraftStatus::Ready => DraftStatus::Ready,
                _ => DraftStatus::Drafting,
            },
            lint: None,
            sections: None,
        };
        edit.moved |= moved(&held.body, &back.body);
        // A draft from before there were blocks has none, and is one text.
        let kept = Some(back.sections.as_slice()).filter(|kept| !kept.is_empty());
        let draft = self.write_draft(review_id, new, DraftWriter::BroughtBack, kept)?;

        let before = Posts::of(&held, &blocks);
        let now_blocks = self.draft_sections(review_id)?;
        let now = Posts::of(&draft, &now_blocks);
        let in_blocks = now_blocks.iter().any(|block| block.finding_seq.is_some());
        self.note_edit(
            review_id,
            edit,
            (before.lines.into_iter().collect(), before.findings),
            (now.lines.into_iter().collect(), now.findings),
            &blocks,
            in_blocks,
            None,
        )?;
        write.commit()?;
        Ok(draft)
    }

    /// Every version, and what became of what the developer typed, for the page.
    pub fn draft_history(&self, review_id: i64) -> Result<DraftHistory> {
        let draft = self.get_draft(review_id)?;
        let versions = self.draft_versions(review_id)?;
        let edit = self.edit_since(review_id, false)?;
        // A decision about a finding writes a version too, and is not somebody's new text.
        let written = |by: DraftWriter| {
            versions
                .iter()
                .rev()
                .find(move |one| one.written_by == Some(by))
        };
        let theirs = [DraftWriter::Developer, DraftWriter::BroughtBack]
            .into_iter()
            .filter_map(&written)
            .max_by_key(|one| one.version);
        let agents = written(DraftWriter::Session);
        let told = match (theirs, agents) {
            (None, _) => None,
            (Some(theirs), Some(agents)) if agents.version > theirs.version => {
                // Their words in a finding they rewrote can still be asked for then, and the draft
                // is no less a new one.
                let sent_back = draft.sent_back_at >= Some(theirs.written_at);
                if sent_back && draft.status != DraftStatus::SentBack {
                    Some((DraftStory::RewrittenAfterSendBack, agents.written_at))
                } else if let Some(edit) = &edit {
                    // Asked of the draft as it is, not remembered from when it was written: a
                    // line can be let through then, and a decision can take one out since.
                    let posts = Posts::of(&draft, &self.draft_sections(review_id)?);
                    let places = self.lines_with_a_place(review_id, edit)?;
                    let all_in = check(edit, &places, &posts, &[]).is_ok_and(|passed| {
                        passed.came_back.is_empty()
                            && passed.not_in.is_empty()
                            && !(edit.moved && moved(&theirs.body, &draft.body))
                    });
                    let story = if all_in {
                        DraftStory::ChangesTakenIn
                    } else {
                        DraftStory::ChangesPartlyTakenIn
                    };
                    Some((story, agents.written_at))
                } else if sent_back {
                    Some((DraftStory::RewrittenAfterSendBack, agents.written_at))
                } else {
                    None
                }
            }
            (Some(theirs), _) if theirs.written_by == Some(DraftWriter::BroughtBack) => {
                Some((DraftStory::BroughtBack, theirs.written_at))
            }
            (Some(theirs), _) => Some((DraftStory::Edited, theirs.written_at)),
        };
        let edited = matches!(told, Some((DraftStory::Edited, _)));
        Ok(DraftHistory {
            meanwhile: edit.filter(|_| edited).and_then(|edit| edit.meanwhile),
            story: told.map(|(story, _)| story),
            at: told.map(|(_, at)| at),
            changed_since: self.changed_since(&draft, &versions)?,
            versions,
        })
    }

    /// What bringing each earlier version back would undo.
    fn changed_since(&self, draft: &Draft, versions: &[DraftVersion]) -> Result<Vec<ChangedSince>> {
        let findings = self.list_findings(draft.review_id)?;
        let decided = self.list_outcomes(draft.review_id)?;
        let taken_out = self
            .held_edit(draft.review_id)?
            .map(|edit| edit.findings_out)
            .unwrap_or_default();
        let theirs = |seq: i64, kinds: &[OutcomeKind], since: Timestamp| {
            decided.iter().any(|one| {
                one.finding_seq == seq
                    && one.actor == Actor::Developer
                    && kinds.contains(&one.kind)
                    && one.occurred_at >= since
            })
        };
        let in_it_now = named_in(&draft.body);
        let mut found = Vec::new();
        for one in versions.iter().rev().skip(1).rev() {
            let named = named_in(&one.own_text());
            for finding in &findings {
                let seq = finding.seq;
                let Some(grades) = named.get(&seq) else {
                    continue;
                };
                let was = grades.iter().find(|was| **was != finding.severity);
                let change = if !finding.is_posted() {
                    // A draft that still has it posts it either way.
                    if in_it_now.contains_key(&seq) {
                        continue;
                    }
                    FindingChange::TakenOut {
                        by_developer: taken_out.contains(&seq)
                            || finding.round_status_by == Some(DecidedBy::Developer)
                            || theirs(seq, TAKES_IT_OUT, Timestamp::MIN),
                    }
                } else if let Some(was) =
                    was.filter(|_| theirs(seq, &[OutcomeKind::Regraded], one.written_at))
                {
                    FindingChange::Regraded {
                        was: *was,
                        now: finding.severity,
                    }
                } else {
                    continue;
                };
                found.push(ChangedSince {
                    version: one.version,
                    finding_seq: seq,
                    change,
                });
            }
        }
        Ok(found)
    }

    /// What a new change of the developer is added to.
    ///
    /// A draft that was sent back is the session's to change, except for the findings they
    /// rewrote. What they type after that counts from there.
    fn edit_so_far(&self, held: &Draft) -> Result<DraftEdit> {
        let edit = self.draft_edit(held.review_id)?;
        let edit = match held.status {
            DraftStatus::SentBack => self.left_after_a_send_back(held.review_id, edit)?,
            _ => edit,
        };
        Ok(edit.unwrap_or_default())
    }

    /// What is left of an edit once the developer has sent the draft back: the findings they
    /// rewrote, as they left them (DEV-1804).
    ///
    /// The other words may change, because their note may ask for that. A finding whose block
    /// still says that they rewrote it needs nothing here: [`Store::refuse_to_undo_decisions`]
    /// reads the block. This is for the one whose block was dropped by a save in the editor.
    fn left_after_a_send_back(
        &self,
        review_id: i64,
        edit: Option<DraftEdit>,
    ) -> Result<Option<DraftEdit>> {
        let Some(mut edit) = edit else {
            return Ok(None);
        };
        let versions = self.draft_versions(review_id)?;
        let rewritten = self.rewritten_in_the_text(review_id, &edit, &versions)?;
        // Every version, because a line they took out of the finding is only in an older one.
        let mut about: BTreeSet<String> = versions
            .iter()
            .flat_map(|one| split(&one.body, &one.sections, &rewritten).inside)
            .collect();
        // A corrected line belongs where the line it replaced stood (DEV-1818).
        if let Some(typed) = versions.iter().find(|one| one.version == edit.version) {
            for seq in &rewritten {
                let Split { inside, outside } = took_the_place(&versions, typed, *seq);
                about.retain(|line| !outside.contains(line));
                about.extend(inside);
            }
        }
        edit.findings_kept.retain(|seq| rewritten.contains(seq));
        edit.added.retain(|line| about.contains(&same(line)));
        edit.removed.retain(|line| about.contains(&same(line)));
        edit.findings_removed.clear();
        edit.moved = false;
        edit.meanwhile = None;
        Ok(Some(edit).filter(|edit| !edit.is_empty()))
    }

    /// The findings of an edit that the developer rewrote, and whose block does not say so any
    /// more because a save in the editor dropped it.
    fn rewritten_in_the_text(
        &self,
        review_id: i64,
        edit: &DraftEdit,
        versions: &[DraftVersion],
    ) -> Result<BTreeSet<i64>> {
        let in_its_block: BTreeSet<i64> = self
            .draft_sections(review_id)?
            .into_iter()
            .filter(|block| block.posted && block.rewritten())
            .filter_map(|block| block.finding_seq)
            .collect();
        Ok(versions
            .iter()
            .flat_map(|one| &one.sections)
            .filter(|block| block.rewritten())
            .filter_map(|block| block.finding_seq)
            .filter(|seq| edit.findings_kept.contains(seq) && !in_its_block.contains(seq))
            .collect())
    }

    /// The lines that have to stay in a finding the developer rewrote, by finding (DEV-1810).
    ///
    /// Where they left a line is what counts. One they moved out of the finding themselves, or
    /// typed somewhere else, may stand anywhere, and so may one that could be either.
    fn lines_with_a_place(&self, review_id: i64, edit: &DraftEdit) -> Result<Places> {
        let versions = self.draft_versions(review_id)?;
        let Some(typed) = versions.iter().find(|one| one.version == edit.version) else {
            return Ok(Places::new());
        };
        let mut places = Places::new();
        for seq in self.rewritten_in_the_text(review_id, edit, &versions)? {
            let theirs: BTreeSet<String> = versions
                .iter()
                .flat_map(|one| &one.sections)
                .filter(|block| block.finding_seq == Some(seq) && block.rewritten())
                .chain(last_block(&versions, typed.version, seq).map(|(_, block)| block))
                .flat_map(|block| block_lines(block.title.as_deref(), &block.text))
                .collect();
            let mut inside = in_the_finding(&typed.body, seq, theirs);
            inside.extend(took_the_place(&versions, typed, seq).inside);
            places.insert(seq, inside);
        }
        Ok(places)
    }

    /// Keep what the developer just changed, beside what they changed before.
    #[allow(clippy::too_many_arguments)]
    fn note_edit(
        &self,
        review_id: i64,
        mut edit: DraftEdit,
        (was, named_before): (Vec<String>, BTreeSet<i64>),
        (is, named_now): (Vec<String>, BTreeSet<i64>),
        blocks: &[DraftSection],
        in_blocks: bool,
        meanwhile: Option<i64>,
    ) -> Result<()> {
        let added = missing_from(&was, &is);
        let removed = missing_from(&is, &was);

        replace(&mut edit.added, &removed, added);
        let again: Vec<String> = edit.added.clone();
        replace(&mut edit.removed, &again, removed);
        edit.findings_removed.retain(|seq| !named_now.contains(seq));
        edit.findings_removed
            .extend(named_before.difference(&named_now));
        edit.findings_removed.sort_unstable();
        edit.findings_removed.dedup();

        // The editor saves the draft as one text, without the blocks. What the developer said
        // about a finding with the page's buttons is only in the blocks, so it is kept here.
        if !in_blocks {
            for block in blocks.iter().filter(|block| block.posted) {
                let Some(seq) = block.finding_seq else {
                    continue;
                };
                if edit.findings_removed.contains(&seq)
                    || self.developer_decided(review_id, seq)?.is_none()
                {
                    continue;
                }
                if !edit.findings_kept.contains(&seq) {
                    edit.findings_kept.push(seq);
                }
                if block.rewritten() {
                    let theirs = block.title.iter().map(String::as_str);
                    let theirs = theirs.chain(block.text.lines()).collect::<Vec<_>>();
                    let mut theirs = lines(&theirs.join("\n"));
                    if named_before.contains(&seq) {
                        // They were in the text, so what they left there is what counts.
                        theirs.retain(|line| is.contains(line));
                        if block.title != block.agent_title {
                            theirs.extend(is.iter().filter(|line| names(line, seq)).cloned());
                        }
                    }
                    replace(&mut edit.added, &[], theirs);
                }
            }
        }
        let gone = edit.findings_removed.clone();
        edit.findings_kept.retain(|seq| !gone.contains(seq));
        edit.version = self
            .newest_draft_version(review_id)?
            .expect("the draft was just written");
        edit.meanwhile = meanwhile;
        self.keep_edit(review_id, Some(&edit))
    }

    /// [`Store::put_draft`], for a session: what the developer decided and typed stays.
    ///
    /// A finding they kept stays in the draft, and the words they gave one with Rewrite stay as
    /// they are. After an edit in the editor, `after_edit` names the version the session read,
    /// and the new draft has to have taken the edit in.
    pub fn put_draft_from_session(
        &self,
        review_id: i64,
        new: NewDraft,
        after_edit: Option<i64>,
    ) -> Result<WrittenDraft> {
        let write = Write::begin(&self.conn)?;
        let held = self.find_draft(review_id)?;
        let mut edit = self.draft_edit(review_id)?;
        if let Some(edit) = &edit {
            // The status first: on an approved draft the edit is not what is in the way.
            if let Some(status) = held.as_ref().map(|draft| draft.status) {
                if status.is_writable() && after_edit != Some(edit.version) {
                    let sent_back = status == DraftStatus::SentBack;
                    return Err(StoreError::DraftEdited {
                        review_id,
                        version: edit.version,
                        problem: (!sent_back).then(|| not_read(edit)),
                    });
                }
            }
        }
        self.refuse_to_undo_decisions(review_id, new.sections.as_deref(), edit.as_ref())?;
        if held.is_some_and(|draft| draft.status == DraftStatus::SentBack) {
            // From the record and not from `edit`, so that raising a finding again still brings
            // its words back. It stays for the drafts after this one.
            let left = self.left_after_a_send_back(review_id, self.held_edit(review_id)?)?;
            self.keep_edit(review_id, left.as_ref())?;
            edit = self.draft_edit(review_id)?;
        }

        let own = match &new.sections {
            Some(sections) => sections
                .iter()
                .flat_map(|section| lines(&section.text))
                .collect(),
            None => lines(&new.body),
        };
        let draft = self.write_draft(review_id, new, DraftWriter::Session, None)?;
        let mut let_through = LetThrough::default();
        if let Some(edit) = &edit {
            let posts = Posts::of(&draft, &self.draft_sections(review_id)?);
            let places = self.lines_with_a_place(review_id, edit)?;
            let_through = check(edit, &places, &posts, &own)
                .map_err(|problem| refusal(review_id, edit, problem))?;
        }
        write.commit()?;
        Ok(WrittenDraft {
            draft,
            came_back: let_through.came_back,
            not_in: let_through.not_in,
        })
    }

    /// [`Store::put_draft_from_session`], for a session that says which commit it read.
    ///
    /// Refused when the round is at another one: a harvest moves a round without telling the
    /// session. **Without a commit the draft is kept, and cannot go out as a self-review**,
    /// because the round's own commit would be a guess about what was read (DEV-2124).
    pub fn put_draft_written_for(
        &self,
        review_id: i64,
        new: NewDraft,
        after_edit: Option<i64>,
        commit: Option<&str>,
    ) -> Result<WrittenDraft> {
        let commit = commit.map(str::trim).filter(|commit| !commit.is_empty());
        let write = Write::begin(&self.conn)?;
        if let Some(commit) = commit {
            let head = self.get_review(review_id)?.head_sha;
            // One letter would match too much to say what was read.
            if commit.len() < 7 || !same_commit(commit, &head) {
                return Err(StoreError::InvalidValue {
                    field: "commit",
                    value: commit.to_string(),
                    expected: format!(
                        "{head}, the commit that the review is at now, or at least seven \
                         characters of it. Look at it before you write the draft"
                    ),
                });
            }
        }
        let written = self.put_draft_from_session(review_id, new, after_edit)?;
        if commit.is_none() {
            self.conn.execute(
                "UPDATE drafts SET written_at_head = NULL WHERE review_id = ?1",
                params![review_id],
            )?;
        }
        write.commit()?;
        Ok(written)
    }

    /// Refuse a draft that leaves out a finding the developer kept or replaces words they gave
    /// one with Rewrite.
    fn refuse_to_undo_decisions(
        &self,
        review_id: i64,
        sections: Option<&[NewDraftSection]>,
        edit: Option<&DraftEdit>,
    ) -> Result<()> {
        let given = |seq: i64| {
            sections
                .into_iter()
                .flatten()
                .find(|section| section.finding_seq == Some(seq))
        };
        let refuse = |seq: i64, act: &'static str| -> Result<()> {
            match self.developer_decided(review_id, seq)? {
                Some(decision) => Err(StoreError::DeveloperDecided {
                    review_id,
                    seq,
                    decision,
                    act,
                }),
                None => Ok(()),
            }
        };
        for block in self.draft_sections(review_id)? {
            let Some(seq) = block.finding_seq.filter(|_| block.posted) else {
                continue;
            };
            match given(seq) {
                None => refuse(seq, "leave it out of the draft")?,
                Some(given)
                    if block.rewritten()
                        && (given.title != block.title || given.text != block.text) =>
                {
                    refuse(seq, "replace the title or text they wrote for it")?;
                }
                Some(_) => {}
            }
        }
        for &seq in edit.iter().flat_map(|edit| &edit.findings_kept) {
            if given(seq).is_none() && self.get_finding(review_id, seq)?.is_posted() {
                refuse(seq, "leave it out of the draft")?;
            }
        }
        Ok(())
    }
}

/// The lines that have to stay in a finding, by finding, as they are compared.
type Places = BTreeMap<i64, BTreeSet<String>>;

/// What a draft posts, as lines: its body, and the comments that go on the code.
struct Posts {
    lines: BTreeSet<String>,
    findings: BTreeSet<i64>,
    /// The title of each finding that is a block of its own.
    titles: BTreeMap<i64, String>,
    /// The lines of each of those blocks.
    in_blocks: Places,
}

impl Posts {
    fn of(draft: &Draft, blocks: &[DraftSection]) -> Self {
        let mut text = vec![draft.body.clone()];
        let mut findings = headed(&draft.body);
        let mut titles = BTreeMap::new();
        let mut in_blocks = Places::new();
        for block in blocks.iter().filter(|block| block.posted) {
            text.extend(block.title.clone());
            text.push(block.text.clone());
            findings.extend(block.finding_seq);
            if let Some(seq) = block.finding_seq {
                in_blocks.insert(seq, block_lines(block.title.as_deref(), &block.text));
            }
            if let (Some(seq), Some(title)) = (block.finding_seq, &block.title) {
                titles.insert(seq, same(title));
            }
        }
        Posts {
            lines: lines(&text.join("\n"))
                .iter()
                .map(|line| same(line))
                .collect(),
            findings,
            titles,
            in_blocks,
        }
    }
}

/// Whether a session's new draft has taken the developer's edit in, and if not, why.
///
/// **The one place that decides it**, so that how strict it is can be changed here:
///
/// - every line they added is in it, word for word, and one they wrote for a finding with Rewrite
///   is in that finding (`places`);
/// - a finding they removed is not in it;
/// - a line they removed is not in what the session wrote.
///
/// This cannot be held for every line. Review Desk writes some itself from the finding: a row
/// of the index, and the grade in a heading. And a line of one or two words that is back may be
/// there for another reason. Those are let through and handed back, so that the session and the
/// developer can see them.
fn check(
    edit: &DraftEdit,
    places: &Places,
    posts: &Posts,
    own: &[String],
) -> std::result::Result<LetThrough, String> {
    let mut absent: Vec<&String> = Vec::new();
    let mut not_in: Vec<String> = Vec::new();
    for (seq, theirs) in places {
        // Without a block there is only the whole draft to look in.
        let Some(block) = posts.in_blocks.get(seq) else {
            continue;
        };
        let gone: Vec<&String> = edit
            .added
            .iter()
            .filter(|line| theirs.contains(&same(line)) && !block.contains(&same(line)))
            .collect();
        if !gone.is_empty() {
            return Err(format!("The block about F{seq} lacks {}", put_in(&gone)));
        }
    }
    for line in &edit.added {
        if posts.lines.contains(&same(line)) {
            continue;
        }
        let heading =
            heading(line).and_then(|(seq, title)| Some((seq, title, posts.titles.get(&seq)?)));
        match heading {
            Some((seq, title, now)) if same(title) != *now => {
                return Err(format!("Give the block about F{seq} the title “{title}”"));
            }
            Some(_) => not_in.push(line.clone()),
            None if posts.titles.keys().any(|seq| in_the_index(line, *seq)) => {
                not_in.push(line.clone());
            }
            None => absent.push(line),
        }
    }
    if !absent.is_empty() {
        return Err(format!("This draft lacks {}", put_in(&absent)));
    }
    if let Some(seq) = edit
        .findings_removed
        .iter()
        .find(|seq| posts.findings.contains(seq))
    {
        return Err(format!(
            "They took F{seq} out of the draft. Leave out the block about it"
        ));
    }
    let own: BTreeSet<String> = own.iter().map(|line| same(line)).collect();
    let (back, let_through): (Vec<&String>, Vec<&String>) = edit
        .removed
        .iter()
        .filter(|line| posts.lines.contains(&same(line)))
        .partition(|line| own.contains(&same(line)) && words(line) >= 3);
    if !back.is_empty() {
        return Err(format!(
            "This draft brings back {} they removed. Leave {} out: {}",
            counted(back.len()),
            if back.len() == 1 { "it" } else { "them" },
            quoted(&back)
        ));
    }
    Ok(LetThrough {
        came_back: let_through.into_iter().cloned().collect(),
        not_in,
    })
}

/// What a draft was accepted with, though it is not what the developer left.
#[derive(Debug, Default)]
struct LetThrough {
    came_back: Vec<String>,
    not_in: Vec<String>,
}

fn not_read(edit: &DraftEdit) -> String {
    format!(
        "Take their changes in: {} added, {} removed{}{}",
        counted(edit.added.len()),
        edit.removed.len(),
        if edit.moved { ", some moved" } else { "" },
        match edit.findings_removed.as_slice() {
            [] => String::new(),
            gone => format!(
                ", and without {}",
                gone.iter()
                    .map(|seq| format!("F{seq}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    )
}

fn refusal(review_id: i64, edit: &DraftEdit, problem: String) -> StoreError {
    StoreError::DraftEdited {
        review_id,
        version: edit.version,
        problem: Some(problem),
    }
}

fn counted(lines: usize) -> String {
    match lines {
        1 => "1 line".to_string(),
        more => format!("{more} lines"),
    }
}

fn put_in(lines: &[&String]) -> String {
    format!(
        "{} they wrote. Put {} in word for word, each on a line of its own: {}",
        counted(lines.len()),
        if lines.len() == 1 { "it" } else { "them" },
        quoted(lines)
    )
}

/// The first few lines whole, because they have to be copied word for word.
fn quoted(lines: &[&String]) -> String {
    let shown: Vec<String> = lines
        .iter()
        .take(5)
        .map(|line| format!("“{line}”"))
        .collect();
    match lines.len().saturating_sub(5) {
        0 => shown.join(" · "),
        more => format!("{} · and {more} more", shown.join(" · ")),
    }
}

/// The lines of a text that say something, without the space around them.
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// The lines of a finding's block, as they are compared.
fn block_lines(title: Option<&str>, text: &str) -> BTreeSet<String> {
    title
        .into_iter()
        .chain([text])
        .flat_map(lines)
        .map(|line| same(&line))
        .collect()
}

/// A line as it is compared: without quote marks in front, and one space between words.
///
/// A finding's text moves between the body and a comment, and the comment puts it in a quote.
fn same(line: &str) -> String {
    line.trim_start_matches(['>', ' '])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn words(line: &str) -> usize {
    line.split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .count()
}

/// The lines of `these` that are not in `those`.
fn missing_from(those: &[String], these: &[String]) -> Vec<String> {
    let those: BTreeSet<String> = those.iter().map(|line| same(line)).collect();
    let mut missing: Vec<String> = Vec::new();
    for line in these {
        if !those.contains(&same(line)) && !missing.contains(line) {
            missing.push(line.clone());
        }
    }
    missing
}

/// Whether the lines that are in both texts are in another order.
fn moved(before: &str, after: &str) -> bool {
    let in_order = |text: &str| {
        lines(text)
            .iter()
            .map(|line| same(line))
            .collect::<Vec<_>>()
    };
    let (before, after) = (in_order(before), in_order(after));
    let in_both = |these: &[String], those: &[String]| {
        let those: BTreeSet<&String> = those.iter().collect();
        these
            .iter()
            .filter(|line| those.contains(line))
            .cloned()
            .collect::<Vec<_>>()
    };
    in_both(&before, &after) != in_both(&after, &before)
}

/// Take `out` out of `kept`, and put `new` in.
fn replace(kept: &mut Vec<String>, out: &[String], new: Vec<String>) {
    let out: BTreeSet<String> = out.iter().map(|line| same(line)).collect();
    kept.retain(|line| !out.contains(&same(line)));
    for line in new {
        if !kept.contains(&line) {
            kept.push(line);
        }
    }
}

/// The findings that have a section of their own in a body: `### Blocker · F1 · …`.
fn headed(body: &str) -> BTreeSet<i64> {
    body.lines()
        .filter(|line| line.starts_with("##"))
        .filter_map(|line| {
            line.split('·')
                .find_map(|part| part.trim().strip_prefix('F')?.parse().ok())
        })
        .collect()
}

/// The developer's decisions after which a finding does not post.
const TAKES_IT_OUT: &[OutcomeKind] = &[
    OutcomeKind::Cut,
    OutcomeKind::Ticketed,
    OutcomeKind::Rejected,
    OutcomeKind::Withdrawn,
];

/// The findings a text names in a heading or a row of the index, with the grades it gives them.
fn named_in(text: &str) -> BTreeMap<i64, Vec<Severity>> {
    let mut found: BTreeMap<i64, Vec<Severity>> = BTreeMap::new();
    for line in lines(text) {
        // Of a row, the first cell: the title in another one may name a finding too.
        let named = match line.strip_prefix('|') {
            Some(row) => format!("## {}", row.split('|').next().unwrap_or_default()),
            None => line,
        };
        for seq in headed(&named) {
            let grade = named.split('·').next().unwrap_or_default().trim();
            found.entry(seq).or_default().extend(
                Severity::ALL
                    .iter()
                    .filter(|one| grade.ends_with(one.label())),
            );
        }
    }
    found
}

/// The finding and the title of a heading as Review Desk writes it: `### Should · F1 · Title`.
fn heading(line: &str) -> Option<(i64, &str)> {
    let mut parts = line.strip_prefix("##")?.splitn(3, '·').skip(1);
    let seq = parts.next()?.trim().strip_prefix('F')?.parse().ok()?;
    Some((seq, parts.next()?.trim()))
}

fn names(line: &str, seq: i64) -> bool {
    heading(line).is_some_and(|(named, _)| named == seq)
}

/// Whether a line is this finding's row of the index: `| Should · F1 | … |`.
fn in_the_index(line: &str, seq: i64) -> bool {
    line.starts_with('|') && line.contains(&format!("· F{seq} |"))
}

/// The lines that are in this finding without a doubt, in a text the developer typed.
///
/// `theirs` are the lines of the blocks they rewrote. In the text nothing says where a finding
/// ends: a paragraph after it can be a part of it or the next piece of prose. So a line that is
/// not one of theirs is in the finding only when one of theirs still follows it there, and a
/// heading that is not one of theirs ends the finding. A finding that is a comment on the code is
/// not in the text at all, and then all of theirs are its lines.
fn in_the_finding(body: &str, seq: i64, theirs: BTreeSet<String>) -> BTreeSet<String> {
    let (its_lines, outside) = from_its_heading(body, seq, &theirs);
    let mut inside = BTreeSet::new();
    let mut maybe = Vec::new();
    for line in its_lines {
        if !theirs.contains(&line) {
            maybe.push(line);
            continue;
        }
        // A line as short as the end of a code block can be in the prose after it too.
        if words(&line) >= 3 {
            inside.extend(maybe.drain(..));
        }
        inside.insert(line);
    }
    let elsewhere = |line: &String| outside.contains(line);
    inside.extend(theirs.into_iter().filter(|line| !elsewhere(line)));
    inside
}

/// The lines under a finding's heading up to the next one, and all the other ones, as they are
/// compared. A heading that is one of `theirs` is a part of the finding.
fn from_its_heading(
    body: &str,
    seq: i64,
    theirs: &BTreeSet<String>,
) -> (Vec<String>, BTreeSet<String>) {
    let (mut its_lines, mut outside) = (Vec::new(), BTreeSet::new());
    let (mut in_it, mut code) = (false, false);
    for line in lines(body) {
        if line.starts_with("```") {
            code = !code;
        }
        let level = line.chars().take_while(|c| *c == '#').count();
        let line = same(&line);
        if !code && (1..=3).contains(&level) {
            if headed(&line).contains(&seq) {
                in_it = true;
                continue;
            }
            in_it = in_it && theirs.contains(&line);
        }
        if in_it {
            its_lines.push(line);
        } else {
            outside.insert(line);
        }
    }
    (its_lines, outside)
}

/// The last draft before a text the developer typed in which this finding is a block of its own.
fn last_block(
    versions: &[DraftVersion],
    typed: i64,
    seq: i64,
) -> Option<(&DraftVersion, &KeptSection)> {
    let before = versions.iter().rev().filter(|one| one.version < typed);
    before
        .flat_map(|one| one.sections.iter().map(move |block| (one, block)))
        .find(|(_, block)| block.posted && block.finding_seq == Some(seq))
}

/// The lines the developer corrected, by where the line they replaced stood: in this finding, or
/// in the text after it. The lines they replaced in the text after it are there too.
///
/// The last draft in which the finding is a block of its own says where it ended. A new line
/// replaced an old one when both are between the same two lines that were left alone, and are
/// alike. When it is like lines on both sides, or like none, it could be either, and is in
/// neither set. A line that stands anywhere else too, in this finding or in another one, is not
/// in the text after it: it could be the other one that has to stay.
fn took_the_place(versions: &[DraftVersion], typed: &DraftVersion, seq: i64) -> Split {
    let mut found = Split::default();
    let Some((before, block)) = last_block(versions, typed.version, seq) else {
        return found;
    };
    let of_block: Vec<String> = lines(&block.text).iter().map(|line| same(line)).collect();
    let theirs: BTreeSet<String> = of_block.iter().cloned().collect();
    let (was, _) = from_its_heading(&before.body, seq, &theirs);
    let (is, mut elsewhere) = from_its_heading(&typed.body, seq, &theirs);
    let blocks = versions.iter().flat_map(|one| &one.sections);
    elsewhere.extend(
        blocks
            .filter(|block| block.finding_seq.is_some())
            .flat_map(|block| block_lines(block.title.as_deref(), &block.text)),
    );
    // Review Desk can put a line of its own between the heading and the text.
    let Some(start) = (0..was.len()).find(|at| was[*at..].starts_with(&of_block)) else {
        return found;
    };
    let end = start + of_block.len();

    let (mut old, mut new) = (0, 0);
    for (next_old, next_new) in in_both(&was, &is)
        .into_iter()
        .chain([(was.len(), is.len())])
    {
        for line in &is[new..next_new] {
            let replaced = (old..next_old).filter(|at| alike(&was[*at], line));
            let (in_it, after_it): (Vec<usize>, Vec<usize>) = replaced.partition(|at| *at < end);
            if after_it.is_empty() && !in_it.is_empty() {
                found.inside.insert(line.clone());
            } else if in_it.is_empty() && !after_it.is_empty() {
                found.outside.insert(line.clone());
                found
                    .outside
                    .extend(after_it.iter().map(|at| was[*at].clone()));
            } else {
                elsewhere.insert(line.clone());
            }
        }
        (old, new) = (next_old + 1, next_new + 1);
    }
    found.outside.retain(|line| !elsewhere.contains(line));
    found
}

/// Whether one line can be the other one corrected: they share at least half of their words.
fn alike(one: &str, other: &str) -> bool {
    let words = |line: &str| -> BTreeSet<String> {
        line.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let (one, other) = (words(one), words(other));
    let shared = one.intersection(&other).count();
    shared > 0 && shared * 2 >= one.len().max(other.len())
}

/// Where the lines are that two texts share, in the same order in both.
fn in_both(was: &[String], is: &[String]) -> Vec<(usize, usize)> {
    // The most lines that the rest of both texts share, from each pair of places.
    let mut most = vec![vec![0; is.len() + 1]; was.len() + 1];
    for old in (0..was.len()).rev() {
        for new in (0..is.len()).rev() {
            most[old][new] = if was[old] == is[new] {
                most[old + 1][new + 1] + 1
            } else {
                most[old + 1][new].max(most[old][new + 1])
            };
        }
    }
    let (mut old, mut new, mut shared) = (0, 0, Vec::new());
    while old < was.len() && new < is.len() {
        if was[old] == is[new] {
            shared.push((old, new));
            (old, new) = (old + 1, new + 1);
        } else if most[old + 1][new] >= most[old][new + 1] {
            old += 1;
        } else {
            new += 1;
        }
    }
    shared
}

/// The lines of a draft, by whether they are about some findings.
#[derive(Default)]
struct Split {
    inside: BTreeSet<String>,
    outside: BTreeSet<String>,
}

/// The lines of a draft that are about these findings, and the other ones.
///
/// In a text without blocks nothing says whether a heading after a finding is a part of it or
/// the next section. The lines under such a heading are in neither set.
fn split(body: &str, blocks: &[KeptSection], about: &BTreeSet<i64>) -> Split {
    let Split {
        mut inside,
        mut outside,
    } = Split::default();
    let (mut theirs, mut unsure, mut code) = (false, false, false);
    for line in lines(body) {
        if line.starts_with("```") {
            code = !code;
        }
        let level = line.chars().take_while(|c| *c == '#').count();
        if !code && (1..=3).contains(&level) {
            let named = headed(&line);
            unsure = named.is_empty() && (theirs || unsure);
            theirs = named.iter().any(|seq| about.contains(seq));
        }
        if theirs || about.iter().any(|seq| in_the_index(&line, *seq)) {
            inside.insert(same(&line));
        } else if !unsure {
            outside.insert(same(&line));
        }
    }
    for block in blocks.iter().filter(|block| block.finding_seq.is_some()) {
        let theirs = block.finding_seq.is_some_and(|seq| about.contains(&seq));
        let text = block.title.iter().chain([&block.text]);
        for line in text.flat_map(|text| lines(text)) {
            if theirs {
                inside.insert(same(&line));
            } else if block.posted {
                outside.insert(same(&line));
            }
        }
    }
    Split { inside, outside }
}

impl From<DraftSection> for KeptSection {
    fn from(block: DraftSection) -> Self {
        KeptSection {
            kind: block.kind,
            finding_seq: block.finding_seq,
            title: block.title,
            text: block.text,
            agent_title: block.agent_title,
            agent_text: block.agent_text,
            posted: block.posted,
        }
    }
}

impl KeptSection {
    /// [`DraftSection::rewritten`], for a block of a version.
    fn rewritten(&self) -> bool {
        differs(
            (&self.title, &self.text),
            (&self.agent_title, &self.agent_text),
        )
    }
}

impl DraftVersion {
    /// The text that comes back as it was. What is in a finding's block is composed again.
    fn own_text(&self) -> String {
        if self.sections.is_empty() {
            return self.body.clone();
        }
        self.sections
            .iter()
            .filter(|block| block.finding_seq.is_none())
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The findings whose text goes on the code: posted, and not in the body.
    pub fn comments(&self) -> Vec<&KeptSection> {
        let headed = headed(&self.body);
        self.sections
            .iter()
            .filter(|block| {
                block.posted && block.finding_seq.is_some_and(|seq| !headed.contains(&seq))
            })
            .collect()
    }
}

fn row_to_version(row: &Row<'_>) -> rusqlite::Result<DraftVersion> {
    let sections: String = row.get("sections")?;
    Ok(DraftVersion {
        review_id: row.get("review_id")?,
        version: row.get("version")?,
        body: row.get("body")?,
        sections: serde_json::from_str(&sections).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        written_by: row.get("written_by")?,
        written_at: row.get("written_at")?,
    })
}
