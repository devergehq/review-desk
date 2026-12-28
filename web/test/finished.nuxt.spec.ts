// @vitest-environment nuxt
import { beforeAll, beforeEach, describe, expect, it } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { flushPromises, type VueWrapper } from '@vue/test-utils'

import { resetDesk, useReviewDesk } from '../app/composables/useReviewDesk'
import { currentSource, loadSource } from '../app/data/sample'

import Draft from '../app/pages/reviews/[id]/draft.vue'
import Reviews from '../app/components/ReviewsList.vue'
import Understand from '../app/pages/reviews/[id]/understanding.vue'
import Overview from '../app/pages/reviews/[id]/index.vue'
import { LOAD_MS, loadDiagrams } from './load-diagrams'

beforeAll(loadDiagrams, LOAD_MS)

/*
 * **A review whose pull request merged or closed, on the screens.**
 *
 * DEV-957. The store and the API hold the rules — `crates/store/tests/finished.rs` and
 * `crates/server/tests/removal.rs` — and these are the two things only a screen can be
 * wrong about: **which control is offered, and what the reader is told.**
 *
 * The record every assertion here reads is Patrick's own, as the fixtures carry it:
 *
 * | Pull request | What the fixture holds |
 * | -- | -- |
 * | `globex/portal#2316` | rounds 1 and 2, both unposted drafts |
 * | `globex/portal#2372` | round 1 posted and replied to, round 2 an unposted draft |
 * | `globex/portal#2350` | four rounds, one posted and three not, **merged on 11 October** |
 *
 * The merged one is where the defect was: three of its four rounds hold no `pr_state` of
 * their own, because the harvest reads the round that was posted. So every claim below
 * about #2350 is a claim about the derivation and not about a column.
 */

const STILL_READING = /Reading [^…]*…/

async function settle(page: VueWrapper) {
  let quiet = 0
  for (let round = 0; round < 200; round += 1) {
    await new Promise(resolve => setTimeout(resolve, 0))
    await flushPromises()
    await page.vm.$nextTick()
    if (STILL_READING.test(page.text())) {
      quiet = 0
      continue
    }
    quiet += 1
    if (quiet >= 2) return
  }
}

async function shown(
  component: Parameters<typeof mountSuspended>[0],
  options?: Parameters<typeof mountSuspended>[1],
) {
  const page = await mountSuspended(component, options)
  await settle(page)
  return page
}

/** Choose one position of a `DecisionTrack` — a radio drawn as a button. */
async function choose(page: VueWrapper, label: string) {
  const found = page.findAll('[role="radio"]').find(one => one.text() === label)
  if (!found) {
    throw new Error(
      `there is no choice labelled ${label}; the page has `
      + `${JSON.stringify(page.findAll('[role="radio"]').map(one => one.text()))}`,
    )
  }
  await found.trigger('click')
  await settle(page)
}

/** The draft page of one review, which is where a sign-off is offered. */
async function draftOf(reviewId: number) {
  return shown(Draft, { route: `/reviews/${reviewId}/draft` })
}

/** The four rounds of merged `globex/portal#2350`, round 1 being the one that posted. */
const MERGED = { posted: 64, unposted: [65, 66, 67] }

beforeEach(async () => {
  await resetDesk()
})

describe('the Reviews list’s Finished view', () => {
  it('offers Finished beside In play, Dismissed and Everything', async () => {
    const page = await shown(Reviews)
    expect(page.findAll('[role="radio"]').map(one => one.text()))
      .toEqual(expect.arrayContaining(['In play', 'Dismissed', 'Finished', 'Everything']))
  })

  it('leaves every round of a merged pull request out of In play', async () => {
    const page = await shown(Reviews)
    expect(page.text()).toContain('Every review in play')
    expect(page.text(), 'no round of a merged pull request is in play')
      .not.toContain('#2350')
    /* And the pull requests that are still open are there, so this is not a dead page. */
    expect(page.text()).toContain('#2316')
  })

  it('draws all four rounds as one row, with three of them in its fold', async () => {
    /*
     * **Four rounds, one pull request, one row.** The design pass's seventh finding: "#2316
     * appears five times on Reviews, once per round, with near-identical titles and
     * status." #2350 is the same shape under Finished — four rounds of one merged pull
     * request — so the row is the pull request and the three earlier rounds open from a
     * fold on it.
     *
     * **And only one of them was ever harvested.** The other three hold no `pr_state`, so
     * a page reading the round's own column would show one row here and leave three rounds
     * reachable from nowhere at all. Which is why the fold is tested for reachability and
     * not merely for existing.
     */
    const page = await shown(Reviews)
    await choose(page, 'Finished')

    expect(page.text()).toContain('The reviews whose pull request merged or closed')
    const rows = page.findAll('.queue-line').filter(row => row.text().includes('#2350'))
    expect(rows, '#2350 is one row').toHaveLength(1)

    const row = rows[0]!
    expect(row.find('.earlier summary').text(), 'the fold says what is behind it')
      .toContain('3 earlier rounds')

    /*
     * **Every round reachable**, the face one through the row's own link and the other
     * three through the fold. This is the page's promise — "every review the record holds,
     * whatever became of it" — and folding may not cost it.
     */
    const reachable = [
      row.find('.row').attributes('href'),
      ...row.findAll('.earlier-link').map(link => link.attributes('href')),
    ]
    for (const id of [MERGED.posted, ...MERGED.unposted]) {
      expect(reachable, `round ${id} is reachable from the list`)
        .toContain(`/reviews/${id}`)
    }
  })

  it('says the pull request merged, and when, rather than that it was dismissed', async () => {
    /*
     * **The two ways off the desk are told apart in words**, which is the issue's own
     * criterion. "Dismissed" over a merge would put a decision in the developer's mouth
     * that nobody made.
     */
    const page = await shown(Reviews)
    await choose(page, 'Finished')

    const row = page.findAll('.queue-line').find(one => one.text().includes('#2350'))!
    expect(row.text()).toContain('Finished — the pull request merged')
    expect(row.text()).toContain('No round of it can be posted')
    expect(row.text(), 'and nobody dismissed it').not.toContain('Dismissed')
    /* The day the record holds, worded as a day rather than as an elapsed figure. */
    expect(row.text()).toMatch(/merged on \d{1,2} [A-Z][a-z]+ \d{4}/)
  })

  it('shows nothing finished as a state of the record, not as an empty database', async () => {
    await resetDesk({ reviews: [], drafts: [] })
    const page = await shown(Reviews)
    /* An empty database draws the fresh card, which is the other sentence entirely. */
    expect(page.text()).toContain('No reviews in play')
  })
})

describe('a superseded round in the Reviews list', () => {
  /*
   * **The third state that is nobody's turn, and the one DEV-957's comment is about.**
   * `globex/portal#2316` round 1 is in play — its pull request is open — and the store refuses
   * every act on it, so the row read "Draft · waiting on you" while its own draft page said
   * "Nothing left to do". Found by a review of this branch.
   */
  it('stays under In play, reads in the past tense, and says why', async () => {
    /*
     * **In the fold of its own pull request's row, which is where an earlier round is
     * now.** It is still on the page in the default view, which is what this test is for;
     * what changed is that #2316 is one row rather than two, and round 1 is behind the
     * fold on it with its sentence intact.
     */
    const page = await shown(Reviews)
    const row = page.findAll('.queue-line').find(one => one.text().includes('#2316'))
    expect(row, '#2316 is in the default view').toBeDefined()

    const fold = row!.find('.row-rounds')
    expect(fold.exists(), 'round 1 is behind a fold on it').toBe(true)
    /*
     * **And the fold's own line says a round behind it was superseded**, so a reader need
     * not open it to learn that something there wants explaining.
     */
    expect(row!.find('.earlier summary').text()).toContain('1 superseded')

    const earlier = fold.findAll('.earlier-round')
      .find(one => one.text().includes('Round 1 of 2'))
    expect(earlier, 'round 1 of #2316 is in the default view').toBeDefined()
    expect(earlier!.text()).toContain('was waiting on you')
    expect(earlier!.text()).toContain('Superseded by round 2')
    expect(earlier!.text(), 'nobody dismissed it').not.toContain('Dismissed')
    expect(earlier!.text(), 'and its pull request has not merged').not.toContain('Finished —')
  })

  it('draws the step with its number on one line and its outcome on the next', async () => {
    /*
     * The shape both lists share since 16 October 2026: a state, then its facts. It was the
     * step and its outcome on one line — wrapping to two at 1440 — and "step 6 of 7" on a
     * third. `test/format.spec.ts` holds the wording; this is the row drawing it.
     */
    const page = await shown(Reviews)
    const row = page.findAll('.queue-line').find(one => one.text().includes('#2316'))!

    expect(row.find('.step').text()).toMatch(/^Draft 6\/7/)
    expect(row.find('.step-of').text()).toBe('waiting on you')

    /*
     * **And the long form is what a screen reader is given.** "Draft 6/7" read aloud is a
     * name and two numbers; the hidden span beside it is the sentence.
     */
    expect(row.find('.step .rd-visually-hidden').text()).toBe(', step 6 of 7')
  })

  it('is in no other view, because it has not left the desk', async () => {
    const page = await shown(Reviews)
    for (const view of ['Dismissed', 'Finished']) {
      await choose(page, view)
      expect(
        page.findAll('.queue-line').filter(one => one.text().includes('#2316')),
        `#2316 is not under ${view}`,
      ).toHaveLength(0)
    }
  })

  it('leaves the newest round saying what it is still waiting for', async () => {
    /*
     * **Read off the row's own cell, not off the whole line.** The line now carries the
     * fold as well, and round 1's sentences are in it — so the question "what does the
     * face of this row say" has to be asked of the face.
     */
    const page = await shown(Reviews)
    const row = page.findAll('.queue-line').find(one => one.text().includes('round 2 of 2'))
    expect(row, 'round 2 of #2316').toBeDefined()

    const face = row!.find('.what').text()
    expect(face).toContain('waiting on you')
    expect(face).not.toContain('was waiting on you')
    expect(face).not.toContain('Superseded')
  })
})

describe('the brief of a review that cannot be posted', () => {
  /*
   * **Confirming a brief is a sign-off too**, and it is one of the four acts the store
   * refuses on a review that has left the desk. The card went on offering the button after
   * that guard was widened — the one failure the issue's own invariant exists to prevent,
   * and the reason `GET /reviews/{id}` carries `not_for_signing` beside the draft page's.
   */
  it('offers no confirmation, and says why instead', async () => {
    const page = await shown(Understand, {
      route: `/reviews/${MERGED.unposted[0]}/understand`,
    })
    expect(page.findAll('button').map(one => one.text()))
      .not.toContain('Confirm the problem')
    expect(page.text()).toContain('Nothing to confirm')
    expect(page.text()).toContain('The pull request merged on')
  })

  it('refuses it in the API too, with the same reason', async () => {
    const refused = await useReviewDesk().confirmBrief(MERGED.unposted[0]!)
    expect(refused.ok).toBe(false)
    expect(refused.error?.code).toBe('conflict')
    expect(refused.error?.message).toContain('merged')
  })

  it('still offers it on a review that is in play', async () => {
    /* Review 17's brief is unconfirmed and its pull request is open. */
    const page = await shown(Understand, { route: '/reviews/17' })
    expect(page.findAll('button').map(one => one.text())).toContain('Confirm the problem')
    expect(page.text()).not.toContain('Nothing to confirm')
  })
})

describe('the draft page of a review that cannot be posted', () => {
  it('says the pull request merged, and on which day', async () => {
    const page = await draftOf(MERGED.unposted[0]!)
    /*
     * **And the heading does not instruct.** "Read it, then sign it off." over a draft this
     * page is refusing to let anybody sign off is the page contradicting itself in its
     * largest type.
     */
    expect(page.text()).toContain('Nothing left to do.')
    expect(page.text()).not.toContain('Read it, then sign it off')
    expect(page.text()).toContain('Not posted — the pull request merged on')
    expect(page.text()).toMatch(/merged on \d{1,2} [A-Z][a-z]+ \d{4}/)
    expect(page.text()).toContain('No round of it can be posted now')
  })

  /*
   * **On Overview now**, which is where the trail is drawn since DEV-1324 put the five tabs
   * where it was. The draft page itself says "Nothing left to do." and carries no trail.
   */
  it('reads its step trail in the past tense too', async () => {
    /*
     * **"Nothing left to do." two lines above "6 Draft · waiting on you"** is the same
     * contradiction the Reviews list carried, on the page a developer is most likely to be
     * reading when they wonder what happened. The record is untouched — step 6 really is
     * `waiting_on_you` — and only the tense the page reads it in changes.
     */
    const page = await shown(Overview, { route: `/reviews/${MERGED.unposted[0]!}` })
    expect(page.text()).toContain('was waiting on you')
    expect(page.text()).not.toContain('Draftwaiting on you')
  })

  it('offers no ticket for the findings it held back either', async () => {
    /*
     * **The fourth of the four acts, in a card of its own.** "File as one ticket for an
     * agent" is `POST …/nit-ticket`, which `request_nit_ticket` refuses on a review off the
     * desk for the reason the other three are refused: it asks an agent to file a ticket,
     * and no agent is coming. Its card is separate from the sign-off panel, which is how it
     * survived the commit that gated the panel — found by a review of that commit.
     *
     * The rows stay: what the review held back is part of the record, and a reader of a
     * finished review still wants to see it.
     */
    const source = loadSource()
    await resetDesk({
      drafts: source.drafts.map(detail =>
        detail.draft.review_id === MERGED.unposted[0]
          ? {
              ...detail,
              held_back: [{
                finding_seq: 1,
                finding_key: 'F1',
                claim: 'The key is read from the job rather than from the delivery',
                severity: 'nit' as const,
                reason: 'a nit; it goes in the ticket',
              }],
            }
          : detail) as typeof source.drafts,
    })

    const page = await draftOf(MERGED.unposted[0]!)
    expect(page.text(), 'the rows are still drawn').toContain('F1')
    expect(page.findAll('button').map(one => one.text()))
      .not.toContain('File as one ticket for an agent')
    expect(page.text()).toContain('There is no ticket to ask for')
  })

  it('offers no ticket on a round that posted either, once its pull request merged', async () => {
    /*
     * **A posted draft is exempt from the page's *sentence* and not from the API's
     * refusal**, and conflating the two put a live button on this page.
     * `request_nit_ticket` has no posted exemption — a round that posted can still hold
     * back nits nobody has ticketed, and the store refuses the ask once the pull request
     * has merged whatever the draft did. Found by a review of this branch.
     *
     * So the page still reads "Posted." — it did post, and saying otherwise would
     * contradict the record — and the button is gone all the same.
     */
    const source = loadSource()
    await resetDesk({
      /*
       * Held back on the **review**, which is where the record keeps it: the draft's
       * `held_back` is what the page draws, and `request_nit_ticket` reads the findings'
       * dispositions. Both, so the page and the refusal are about the same nit.
       */
      reviews: source.reviews.map(detail =>
        detail.review.id === MERGED.posted
          ? {
              ...detail,
              findings: detail.findings.map(one => ({
                ...one,
                disposition: 'held_back' as const,
                disposition_reason: 'a nit; it goes in the ticket',
              })),
              finding_dispositions: { in_draft: 0, held_back: 1, suppressed: 0 },
            }
          : detail) as typeof source.reviews,
      drafts: source.drafts.map(detail =>
        detail.draft.review_id === MERGED.posted
          ? {
              ...detail,
              held_back: [{
                finding_seq: 1,
                finding_key: 'F1',
                claim: 'A dead delivery is retried without its key',
                severity: 'nit' as const,
                reason: 'a nit; it goes in the ticket',
              }],
            }
          : detail) as typeof source.drafts,
    })

    const page = await draftOf(MERGED.posted)
    expect(page.text(), 'it did post, and the page says so').toContain('Posted.')
    expect(page.text(), 'and not that it was never posted').not.toContain('Not posted —')
    expect(page.findAll('button').map(one => one.text()))
      .not.toContain('File as one ticket for an agent')
    expect(page.text()).toContain('There is no ticket to ask for')

    /* And the API refuses it, which is what the button would have run into. */
    const refused = await useReviewDesk().requestNitTicket(MERGED.posted)
    expect(refused.ok).toBe(false)
    expect(refused.error?.message).toContain('merged')
  })

  it('offers no sign-off, and no way to send it back either', async () => {
    /*
     * **Not a disabled button.** Each of the three acts the panel offers asks a session to
     * do something afterwards — post it, file a ticket and post it, rewrite it — and on a
     * merged pull request no session is coming for any of them. A greyed-out "Sign off and
     * post" would still be offering the act, and the API refuses it.
     */
    const page = await draftOf(MERGED.unposted[0]!)
    const labels = page.findAll('button').map(one => one.text())

    expect(page.text()).toContain('Nothing to sign off')
    /* Neither in the page nor as the header's action (DEV-1329). */
    expect(labels.some(label => label.startsWith('Sign off'))).toBe(false)
    const action = page.find('[data-testid="primary-action"]')
    expect(action.exists() && action.text().startsWith('Sign off')).toBe(false)
    expect(labels.some(label => label.includes('Send back'))).toBe(false)
    expect(labels.some(label => label.includes('Ticket what is left'))).toBe(false)
    /* And the draft itself is still there to read, which is what "kept" means. */
    expect(page.text()).toContain('The draft, the findings and your decisions are all still')
  })

  it('still offers the sign-off on the round of a pull request that is open', async () => {
    /*
     * The converse, and the one that would fail silently: a guard that answered "finished"
     * for a pull request nobody has harvested would take the sign-off off every draft on a
     * fresh database. Round 2 of `#2316` is open and unharvested.
     */
    const page = await draftOf(61)
    /* The header's action is the sign-off on Draft (DEV-1329), named for round 2. */
    const action = page.find('button[data-testid="primary-action"]')
    expect(action.exists()).toBe(true)
    expect(action.text()).toContain('Sign off round 2 and post')
    expect(page.text()).not.toContain('Nothing to sign off')
  })

  it('says a superseded round is superseded, and names the round that can post', async () => {
    /*
     * `globex/portal#2316` round 1, which drew the second of Patrick's two rows for one pull
     * request. Its pull request is open, so this is the supersession and not the merge.
     */
    const page = await draftOf(60)
    expect(page.text()).toContain('Not posted — superseded by round 2')
    expect(page.text()).toContain('The author pushed past the commit')
    expect(page.text()).toContain('Nothing left to do.')
    expect(page.text()).toContain('What GitHub will show')
    expect(page.findAll('button').map(one => one.text()).some(label => label.startsWith('Sign off'))).toBe(false)
  })

  /* DEV-2072: its approval ended while it was being sent, so the draft here is a newer one. */
  it('offers no sign-off when the review went up before its approval ended, and links to it', async () => {
    const source = currentSource()
    source.reviews.find(one => one.review.id === 61)!.review.github_review_id = '4140231301'
    /* The sample draft holds a copy of its review; the server reads both from one row. */
    source.drafts.find(one => one.draft.review_id === 61)!.review.github_review_id = '4140231301'
    const page = await draftOf(61)
    expect(page.text()).toContain(
      'This review was sent to GitHub before its approval ended, so nothing more of this round '
      + 'can be posted. Edit the review on GitHub, or wait for the next commit, which starts a '
      + 'new round.',
    )
    const link = page.find('a[href="https://github.com/globex/portal/pull/2316#pullrequestreview-4140231301"]')
    expect(link.text()).toBe('Open it on GitHub')
    /* The draft here can be the text that was sent, or a newer one: the words hold for both. */
    expect(page.text()).toContain('Already on GitHub.')
    expect(page.text()).toContain('The draft in Review Desk')
    expect(page.text()).not.toContain('older version')
    expect(page.text()).not.toContain('Nothing left to do.')
    expect(page.text()).not.toContain('What GitHub will show')
    expect(page.findAll('button').map(one => one.text()).some(label => label.startsWith('Sign off'))).toBe(false)

    const refused = await useReviewDesk().approveDraft(61, 'comment')
    expect(refused.error?.message).toContain('sent before its approval ended')

    source.drafts.find(one => one.draft.review_id === 61)!.draft.status = 'approved'
    expect((await draftOf(61)).text()).toContain('This review was sent to GitHub before its approval ended')
  })

  it('says the pull request merged on a round that is both merged and superseded', async () => {
    /*
     * Round 1 of #2350 posted, so it is not superseded; rounds 2 and 3 are both superseded
     * *and* on a merged pull request. The merge is the bigger fact — once the pull request
     * is over, which round is newest no longer matters — and the page says that one.
     */
    const page = await draftOf(MERGED.unposted[0]!)
    expect(page.text()).toContain('the pull request merged')
    expect(page.text()).not.toContain('superseded by round')
  })

  it('refuses the sign-off itself, with the same reason the page draws', async () => {
    /*
     * **The page offers no button, so this is the race the hidden button cannot cover**: a
     * pull request that merges between the page's read and the press. Sample mode raises
     * the refusals the binary raises — that is what makes a refusal state tested here one
     * that works against the record — so the reason is asserted, not only the code.
     */
    const desk = useReviewDesk()

    const merged = await desk.approveDraft(MERGED.unposted[0]!, 'comment')
    expect(merged.ok).toBe(false)
    expect(merged.error?.code).toBe('conflict')
    expect(merged.error?.message).toContain('merged')

    const superseded = await desk.approveDraft(60, 'comment')
    expect(superseded.ok).toBe(false)
    expect(superseded.error?.code).toBe('conflict')
    expect(superseded.error?.message).toContain('round 2')

    /* And sending it back is refused the same way: it also asks a session to act. */
    const sentBack = await desk.sendBackDraft(MERGED.unposted[0]!, 'raise the retry finding')
    expect(sentBack.ok).toBe(false)
    expect(sentBack.error?.message).toContain('merged')

    /* The round that can post is refused nothing. */
    const live = await desk.approveDraft(61, 'comment')
    expect(live.ok, JSON.stringify(live.error)).toBe(true)
  })

  it('reads as posted rather than as not posted on the round that did post', async () => {
    /*
     * **A review that posted did post.** The sentence DEV-957 asks for is about a draft
     * that never will, and "Not posted" over a review that is on GitHub would be the page
     * contradicting the record.
     */
    const page = await draftOf(MERGED.posted)
    expect(page.text()).toContain('Posted.')
    expect(page.text()).not.toContain('Not posted —')
    expect(page.text()).not.toContain('Nothing to sign off')
  })
})
