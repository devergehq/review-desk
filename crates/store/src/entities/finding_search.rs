//! Searching the findings of every review, for a caller that wants to know whether a mistake
//! has been made before.
//!
//! **This module only reads**, and `tests/finding_search.rs` holds it to that.
//!
//! **It does not say that two findings are the same mistake.** That is the reviewer's to judge.
//! It says on which pull request each one is, because only two pull requests make a repeat.

use rusqlite::params;

use crate::entities::{finding, repo_on_the_record};
use crate::error::{Result, StoreError};
use crate::model::{FindingSearch, FoundFinding, FoundFindings, NamedRule};
use crate::Store;

impl Store {
    /// The findings that have all of these words in their title or claim, newest review first.
    ///
    /// **A finding that was carried into later rounds comes once**, from the newest round that
    /// has it, because that is where the record says what became of it. Dismissed reviews and
    /// findings that were held back or suppressed are searched too: the mistake was made.
    ///
    /// Refused without words and without a rule. An unset shell variable would otherwise get
    /// everything, or nothing, as the answer to a question nobody asked.
    pub fn search_findings(&self, search: &FindingSearch) -> Result<FoundFindings> {
        let words: Vec<String> = search
            .words
            .iter()
            .flat_map(|words| words.split_whitespace())
            .map(str::to_lowercase)
            .collect();
        if words.is_empty() && (search.words.is_some() || search.rule.is_none()) {
            return Err(StoreError::InvalidValue {
                field: "words",
                value: search.words.clone().unwrap_or_default(),
                expected: "at least one word to look for, or a rule and no words".to_string(),
            });
        }
        let repo = search.repo.as_deref().map(repo_on_the_record).transpose()?;
        let (here, key) = match &search.rule {
            None => (None, None),
            // Read first, so a number this record does not have is not an empty answer.
            Some(NamedRule::Here(id)) => (Some(self.get_rule(*id)?.id), None),
            Some(NamedRule::InTheRulebook(key)) if key.trim().is_empty() => {
                return Err(StoreError::InvalidValue {
                    field: "rule",
                    value: key.clone(),
                    expected: "a rule by its key or number, such as R7".to_string(),
                })
            }
            Some(NamedRule::InTheRulebook(key)) => (None, Some(key.trim())),
        };

        // The words are looked for here and not with LIKE, which folds only ASCII letters and
        // gives `%` and `_` a meaning.
        let mut statement = self.conn.prepare(
            "SELECT f.*, v.repo AS in_repo, v.pr AS in_pr, v.round AS in_round
             FROM findings f
             JOIN reviews v ON v.id = f.review_id
             WHERE (?1 IS NULL OR v.repo = ?1)
               AND (?2 IS NULL OR f.rule_id = ?2)
               AND (?3 IS NULL OR f.rule_key = ?3 COLLATE NOCASE)
               AND NOT EXISTS (
                     SELECT 1 FROM findings later
                     JOIN reviews n ON n.id = later.review_id
                     WHERE later.seq = f.seq AND n.repo = v.repo AND n.pr = v.pr
                       AND n.round > v.round
                       AND later.continues_review_id IN (f.review_id, f.continues_review_id))
             ORDER BY v.id DESC, f.seq",
        )?;
        let rows = statement.query_map(params![repo, here, key], |row| {
            Ok(FoundFinding {
                repo: row.get("in_repo")?,
                pr: row.get("in_pr")?,
                round: row.get("in_round")?,
                finding: finding::row_to_finding(row)?,
            })
        })?;
        let mut findings = Vec::new();
        for found in rows {
            let found = found?;
            let title = found.finding.title.as_deref().unwrap_or_default();
            let text = format!("{title}\n{}", found.finding.claim).to_lowercase();
            if words.iter().all(|word| text.contains(word)) {
                findings.push(found);
            }
        }

        let reviews_searched = self.conn.query_row(
            "SELECT COUNT(*) FROM reviews WHERE ?1 IS NULL OR repo = ?1",
            params![repo],
            |row| row.get(0),
        )?;
        Ok(FoundFindings {
            findings,
            reviews_searched,
        })
    }
}
