//! Which dispatcher has a review, so that two of them never start the same one -- DEV-2002.
//!
//! A dispatcher takes a review before it starts a session for it. **Looking and taking are one
//! step**: both happen under the write lock, and the database allows one open taking per
//! review, so one caller wins and every other is told who did.
//!
//! **A taking ends in two ways.** The Mac that took it releases it ([`Store::release_review`]),
//! or the developer does on the page ([`Store::release_taking`]). Nothing here reads how old
//! one is: a time limit could start the same review twice while the first Mac still works.
//!
//! **It belongs to a round.** A push moves the round's head and the taking stays; the next
//! round is another review, which nobody has. A posted round stays taken, so a dispatcher
//! that is late with the same request is told that it was picked up.

use rusqlite::{params, OptionalExtension};

use crate::caller::Caller;
use crate::error::{Result, StoreError};
use crate::model::{
    DiffAtHead, HeadUpdateKind, OpenedReview, Review, ReviewFacts, ReviewLinks, TakeOutcome, Taken,
    TakenReview,
};
use crate::write::Write;
use crate::{normalise, Store};

/// What a Mac is called when the app has not named it, which is only ever this one.
const UNNAMED: &str = "the Mac with the records";

impl Store {
    /// Take the review of this commit, opening it first when the desk does not hold it.
    ///
    /// The commit leads to a review as in [`Store::open_review`], with two differences. **A
    /// caller that does not get the review changes nothing about it**, not even its head. And
    /// a commit that the pull request has moved on from is refused, where opening would start
    /// a new round for it: a dispatcher can hold a request for hours.
    pub fn take_review_of(
        &self,
        repo: &str,
        pr: i64,
        head_sha: &str,
        caller: &Caller,
        facts: &ReviewFacts,
        ledger_id: Option<String>,
    ) -> Result<TakenReview> {
        let session = session_of(caller)?;
        let repo = super::pull_request_on_the_record(repo, pr)?;
        let head = normalise::head_sha(head_sha);

        let tx = Write::begin(&self.conn)?;
        if let Some(newest) = self.newest_round(&repo, pr)? {
            let at_this_head = newest.head_sha == head;
            if at_this_head || !self.review_is_posted(newest.id)? {
                self.refuse_dismissed_taking(&newest)?;
                if let Some(held) = self.held_by_another(&newest, caller, session)? {
                    tx.commit()?;
                    return Ok(held);
                }
            }
            if !at_this_head && self.moved_on_from(&repo, pr, &head)? {
                return Err(old_head(&newest, head));
            }
        }

        let opened = self.open_review_with(&repo, pr, &head, facts, DiffAtHead::Unsaid)?;
        let taken = self.take_open(opened, caller, session, ledger_id)?;
        tx.commit()?;
        Ok(taken)
    }

    /// Take a review that is on the desk, by its id. Only the newest round can be taken: no
    /// session is started for an older one.
    pub fn take_review(
        &self,
        review_id: i64,
        caller: &Caller,
        facts: &ReviewFacts,
        ledger_id: Option<String>,
    ) -> Result<TakenReview> {
        let session = session_of(caller)?;

        let tx = Write::begin(&self.conn)?;
        let review = self.get_review(review_id)?;
        if let Some(newest) = self.newest_round(&review.repo, review.pr)? {
            if newest.id != review.id {
                return Err(old_head(&newest, review.head_sha));
            }
        }
        self.refuse_dismissed_taking(&review)?;
        if let Some(held) = self.held_by_another(&review, caller, session)? {
            tx.commit()?;
            return Ok(held);
        }

        let (repo, pr, head) = (review.repo, review.pr, review.head_sha);
        let opened = self.open_review_with(&repo, pr, &head, facts, DiffAtHead::Unsaid)?;
        let taken = self.take_open(opened, caller, session, ledger_id)?;
        tx.commit()?;
        Ok(taken)
    }

    /// Release a review for the Mac that took it. `None` when nobody has it, which is also
    /// what the same call sent again finds.
    ///
    /// The Mac is compared and not the session: a dispatcher that was started again has a new
    /// session, and has to be able to release what the one before it took.
    pub fn release_review(&self, review_id: i64, caller: &Caller) -> Result<Option<Taken>> {
        let tx = Write::begin(&self.conn)?;
        self.get_review(review_id)?;
        self.note_mac(caller)?;
        let Some(taken) = self.taken(review_id, caller)? else {
            tx.commit()?;
            return Ok(None);
        };
        if !taken.same_mac {
            return Err(StoreError::TakenElsewhere {
                review_id,
                mac_name: taken.mac_name,
            });
        }
        self.end_taking(taken.id, "mac")?;
        tx.commit()?;
        Ok(Some(taken))
    }

    /// Release a review for the developer, on the page. **There is no other caller**: the
    /// command line and the agent tools have no way here.
    ///
    /// `taking_id` is the taking the page drew. When another one has begun since, or none is
    /// left, nothing is written: the developer decided about what they saw.
    pub fn release_taking(&self, review_id: i64, taking_id: i64) -> Result<Taken> {
        let tx = Write::begin(&self.conn)?;
        self.get_review(review_id)?;
        let moved = |moved: String| StoreError::ShownMoved {
            what: "holder",
            review_id,
            moved,
        };
        let taken = match self.taken(review_id, &Caller::default())? {
            None => return Err(moved("nobody has it now".to_string())),
            Some(now) if now.id != taking_id => {
                return Err(moved(format!("{} has taken it since", now.mac_name)))
            }
            Some(taken) => taken,
        };
        self.end_taking(taken.id, "developer")?;
        tx.commit()?;
        Ok(taken)
    }

    /// Who has this review, or `None`. `caller` is who asks, for [`Taken::same_mac`].
    pub fn taken(&self, review_id: i64, caller: &Caller) -> Result<Option<Taken>> {
        // The Mac that rows without a Mac belong to, once one is known.
        let unnamed: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM macs WHERE has_unnamed_rows = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let asking = match &caller.mac {
            Some(mac) if mac.here && unnamed.is_none() => None,
            Some(mac) => Some(mac.id.clone()),
            None => unnamed,
        };

        Ok(self
            .conn
            .query_row(
                "SELECT t.id, t.session, t.taken_at, m.name,
                        coalesce(t.mac, u.id) AS mac
                   FROM review_takings t
                   LEFT JOIN macs u ON u.has_unnamed_rows = 1
                   LEFT JOIN macs m ON m.id = coalesce(t.mac, u.id)
                  WHERE t.review_id = ?1 AND t.released_at IS NULL",
                params![review_id],
                |row| {
                    let mac: Option<String> = row.get("mac")?;
                    Ok(Taken {
                        id: row.get("id")?,
                        same_mac: mac == asking,
                        mac,
                        mac_name: row
                            .get::<_, Option<String>>("name")?
                            .unwrap_or_else(|| UNNAMED.to_string()),
                        session: row.get("session")?,
                        taken_at: row.get("taken_at")?,
                    })
                },
            )
            .optional()?)
    }

    /// Refuse to remove the row of a review somebody has: with the row gone, the next
    /// dispatcher would take the pull request while the first still works on it.
    pub(crate) fn refuse_if_taken(&self, review_id: i64) -> Result<()> {
        match self.taken(review_id, &Caller::default())? {
            None => Ok(()),
            Some(taken) => Err(StoreError::ReviewTaken {
                review_id,
                mac_name: taken.mac_name,
            }),
        }
    }

    /// The answer for a caller that comes second, or `None` when the review is free or is the
    /// caller's already.
    fn held_by_another(
        &self,
        review: &Review,
        caller: &Caller,
        session: &str,
    ) -> Result<Option<TakenReview>> {
        Ok(self
            .taken(review.id, caller)?
            .filter(|taken| !(taken.same_mac && taken.session == session))
            .map(|taken| TakenReview {
                outcome: TakeOutcome::Held,
                taken,
                review: review.clone(),
                created: false,
                head_moved_from: None,
            }))
    }

    /// Write the taking, on a review that no other caller has. Inside the caller's lock.
    fn take_open(
        &self,
        opened: OpenedReview,
        caller: &Caller,
        session: &str,
        ledger_id: Option<String>,
    ) -> Result<TakenReview> {
        self.note_mac(caller)?;
        let id = opened.review.id;
        let review = match ledger_id {
            None => opened.review,
            Some(_) => self.set_review_links(
                id,
                ReviewLinks {
                    ledger_id,
                    ..Default::default()
                },
            )?,
        };

        let outcome = if self.taken(id, caller)?.is_some() {
            TakeOutcome::AlreadyYours
        } else {
            self.conn.execute(
                "INSERT INTO review_takings (review_id, mac, session, taken_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    id,
                    caller.mac.as_ref().map(|mac| &mac.id),
                    session,
                    self.now()
                ],
            )?;
            TakeOutcome::Taken
        };
        let taken = self.taken(id, caller)?.ok_or(StoreError::NotFound {
            entity: "taking of review",
            id: id.to_string(),
        })?;
        Ok(TakenReview {
            outcome,
            taken,
            review,
            created: opened.created,
            head_moved_from: opened.head_moved_from,
        })
    }

    /// Keep the newest name of the calling Mac. The first that calls as the Mac with the
    /// records also becomes the one that rows without a Mac belong to, for good.
    fn note_mac(&self, caller: &Caller) -> Result<()> {
        let Some(mac) = &caller.mac else {
            return Ok(());
        };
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
        Ok(())
    }

    fn end_taking(&self, taking_id: i64, by: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE review_takings SET released_at = ?2, released_by = ?3 WHERE id = ?1",
            params![taking_id, self.now(), by],
        )?;
        Ok(())
    }

    /// Whether this commit was one of the pull request's rounds before now.
    fn moved_on_from(&self, repo: &str, pr: i64, head: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM reviews
                             WHERE repo = ?1 AND pr = ?2 AND head_sha = ?3)
                 OR EXISTS (SELECT 1 FROM round_head_updates u
                              JOIN reviews v ON v.id = u.review_id
                             WHERE v.repo = ?1 AND v.pr = ?2
                               AND u.from_sha = ?3 AND u.kind = ?4)",
            params![repo, pr, head, HeadUpdateKind::Moved],
            |row| row.get(0),
        )?)
    }

    /// The developer said that they do not want this review, so no session is started for it.
    fn refuse_dismissed_taking(&self, review: &Review) -> Result<()> {
        if review.is_dismissed() {
            return Err(StoreError::DismissedReview {
                review_id: review.id,
                act: "taking it",
            });
        }
        Ok(())
    }
}

/// Two dispatchers on one Mac are told apart by their session, so one without is refused:
/// both would be told that the review is theirs.
fn session_of(caller: &Caller) -> Result<&str> {
    caller.session.as_deref().ok_or(StoreError::NoSession)
}

fn old_head(newest: &Review, head: String) -> StoreError {
    StoreError::OldHead {
        repo: newest.repo.clone(),
        pr: newest.pr,
        head,
        round: newest.round,
        head_now: newest.head_sha.clone(),
    }
}
