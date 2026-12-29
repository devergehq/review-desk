// @vitest-environment nuxt
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { flushPromises, type VueWrapper } from '@vue/test-utils'
import { readdirSync, readFileSync } from 'node:fs'
import { resolve } from 'node:path'

import {
  resetDesk,
  useDeskSource,
  useReviewDesk,
} from '../app/composables/useReviewDesk'
import { currentSource, loadSource } from '../app/data/sample'

import type { RulesPage } from '../app/types/desk'
import Inbox from '../app/pages/index.vue'
import Reviews from '../app/components/ReviewsList.vue'
import OneReview from '../app/pages/reviews/[id]/index.vue'
import DraftPreview from '../app/pages/reviews/[id]/draft.vue'
import Rules from '../app/pages/rules.vue'
import Layout from '../app/layouts/default.vue'
import { LOAD_MS, loadDiagrams } from './load-diagrams'

beforeAll(loadDiagrams, LOAD_MS)

/*
 * The five screens, mounted. These check that each one renders from the data layer and
 * that the controls are real, labelled elements — not that it looks right, which is what
 * the screenshots in the pull request are for.
 *
 * **Every read is a request now**, so a mount is not finished when `mountSuspended`
 * resolves: the resource's first read is in flight. `shown` is a mount plus a settle, and
 * `settle` is what every interaction is followed by. A test that forgot it would assert on
 * the loading state and say so clearly, which is why that state has a test of its own.
 */

/**
 * What `DeskState` renders while a read is in flight — `Reading the inbox…`.
 *
 * Named here because `settle` waits for it to go away, and a test helper that waits for a
 * sentence should say which sentence rather than hiding it in a regular expression.
 */
const STILL_READING = /Reading [^…]*…/

/**
 * Let every pending read and re-read finish.
 *
 * **Waits for the loading state to go away, with a bound** — not for a fixed number of
 * rounds, and not merely for the rendered text to stop changing.
 *
 * Both of the simpler instruments have now failed here, and the second one is mine. A
 * fixed twelve rounds is a count tuned to how long the work happened to take, which this
 * file already recorded failing once: "a count tuned to the shape before that change left
 * one of these tests asserting on the loading state". Waiting for the text to stop
 * changing looks like the principled replacement and is worse — the text is *perfectly
 * stable* at "Reading the inbox…" for as long as the dynamic `import()` takes, so it
 * returns early with more confidence and no more information. Both failed the same CI test
 * the same way.
 *
 * The condition that actually matters is that the screen is no longer reading. Once it is
 * not, two more quiet rounds flush whatever the answer renders.
 *
 * A macrotask as well as the microtasks, each round. Choosing the API backend is a dynamic
 * `import()` — the HTTP client is deliberately not in the app shell's static graph — and
 * the first one in a run has a module to load from disk, which no number of
 * `flushPromises` can advance.
 */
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

/**
 * A test's time limit when it navigates the mounted page in-app and waits for the list to
 * follow. The replace lands after several `settle` rounds here (DEV-1373's self-review, P6),
 * and a CI runner took 5–6s where the default limit is 5s.
 */
const SLOW_ROUTE_MS = 20_000

/** Mount a screen and wait for its first read. */
async function shown(
  component: Parameters<typeof mountSuspended>[0],
  options?: Parameters<typeof mountSuspended>[1],
) {
  const page = await mountSuspended(component, options)
  await settle(page)
  return page
}

/** Where the mouse was before a test moves it: the first position seen is not a move (DEV-1689). */
function pointerComesFrom(clientX: number, clientY: number) {
  window.dispatchEvent(new MouseEvent('mousemove', { clientX, clientY }))
}

/** The button with this exact label. */
function button(page: VueWrapper, label: string) {
  return page.findAll('button').find(item => item.text() === label)
}

/**
 * The number beside one of the Pull requests list's tabs, as the tab draws it.
 *
 * **The count moved from the heading to the tab** (DEV-1325): "7 pull requests need you"
 * is *Waiting on you 7* now, and the rule it carried is the same — the number counts the
 * rows drawn under it, each pull request once.
 */
function tabCount(page: VueWrapper, label: string): number | null {
  const tab = page.findAll('[role="tab"]').find(one => one.text().startsWith(label))
  const figure = tab?.find('.tab-count')
  return figure?.exists() ? Number(figure.text()) : null
}

/** Click the button with this label, and let what it started finish. */
async function click(page: VueWrapper, label: string) {
  const found = button(page, label)
  if (!found) throw new Error(`there is no button labelled ${label!}`)
  await found.trigger('click')
  await settle(page)
}

describe('the shell', () => {
  beforeEach(async () => {
    await resetDesk()
  })

  it('marks the records as invented on every screen', async () => {
    const page = await shown(Layout)
    expect(page.text()).toContain('Sample data')
  })

  it('offers a way past the navigation for a keyboard', async () => {
    const page = await shown(Layout)
    expect(page.find('a[href="#main"]').exists()).toBe(true)
    expect(page.find('main#main').exists()).toBe(true)
  })

  /*
   * **Pull requests, Reviews, Rules.** The S screens draw two items, Pull requests and
   * Rules, because by then the Queue and Reviews are one list (DEV-1325). Until they are,
   * Reviews stays: taking it out would leave `/reviews` with no way in, and a page may fold
   * what it draws but never removes any of it. "Pull requests" is the Queue's address under
   * its S name — it was "Queue", not "Inbox", for DEV-876's reason, and it is the list of
   * pull requests now.
   */
  it('names the places you can be', async () => {
    const page = await shown(Layout)
    const places = page.findAll('nav[aria-label="Review Desk"] .nav-label').map(one => one.text())
    expect(places).toEqual(['Pull requests', 'Rules'])
  })

  it('keeps its places, and all of them are links, on a database with nothing in it', async () => {
    await resetDesk({ reviews: [], drafts: [], rules: [] })
    const page = await shown(Layout)
    /*
     * **This asserted the opposite until DEV-930**, and the change is the point. "Reviews"
     * used to go to whichever review happened to be waiting, so on a fresh database there
     * was no review to point at and the item was a disabled label. It is a list now, and a
     * list is somewhere worth being on an empty database — it says the database is empty.
     */
    expect(page.findAll('nav[aria-label="Review Desk"] a').map(link => link.find('.nav-label').text()))
      .toEqual(['Pull requests', 'Rules'])
    expect(page.find('nav span[aria-disabled="true"]').exists()).toBe(false)
  })

  /*
   * **DEV-1323: the sidebar's groups come from the record.** The sample desk's `#412` has
   * an unconfirmed brief *and* a draft, so it is in two inbox arrays — and it is one row,
   * under Waiting on you, saying the brief is the thing that is ready.
   */
  it('lists the desk’s pull requests in four groups, one row each', async () => {
    const page = await shown(Layout)
    const headings = page.findAll('#sidebar .group-heading').map(one => one.text())
    expect(headings.map(text => text.replace(/\d+$/, '').trim())).toEqual([
      'Waiting on you',
      'Being reviewed',
      'Waiting on the author',
      'Done this week',
    ])
    const waiting = page.find('#sidebar .group--waiting_on_you')
    const four12 = waiting.findAll('.side-row').filter(row => row.text().includes('#412'))
    expect(four12).toHaveLength(1)
    expect(four12[0]!.text()).toContain('Brief ready')
    expect(page.findAll('#sidebar .side-row').filter(row => row.text().includes('#412'))).toHaveLength(1)
  })

  it('draws every group on an empty desk, each saying it has none', async () => {
    await resetDesk({ reviews: [], drafts: [], rules: [], review_requests: [], own_prs: [] })
    const page = await shown(Layout)
    expect(page.findAll('#sidebar .group')).toHaveLength(4)
    expect(page.findAll('#sidebar .none').map(one => one.text())).toEqual(['None', 'None', 'None', 'None'])
    /* And nothing records a read of GitHub, so there is no line claiming one. */
    expect(page.find('#sidebar').text()).not.toContain('GitHub read')
  })

  it('links every sidebar row, the one with no round to the list with it selected', async () => {
    /*
     * **DEV-1373.** A row GitHub asked for that no round exists of was a `div`, so clicking
     * it did nothing — "the actual PRs I can't select". It has no review page; it opens the
     * Pull requests list with that pull request selected.
     */
    const page = await shown(Layout)
    const rows = page.findAll('#sidebar .side-row')
    expect(rows.length).toBeGreaterThan(0)
    for (const row of rows) {
      expect(row.element.tagName, row.text()).toBe('A')
      expect(row.attributes('href'), row.text()).toBeTruthy()
    }
    const unstarted = rows.find(row => row.text().includes('#104'))!
    expect(unstarted.text()).toContain('Not started')
    expect(unstarted.attributes('href')).toBe('/?pr=acme/billing-api%23104')
    expect(page.html()).not.toContain('/reviews/null')
  })

  it('opens the review being read in the sidebar', async () => {
    const page = await shown(Layout, { route: '/reviews/17' })
    const open = page.find('#sidebar .side-row[aria-current="page"]')
    expect(open.exists()).toBe(true)
    expect(open.text()).toContain('#412')
  })

  /*
   * **The conversation's column is drawn on a review's pages**, as the place the review's
   * page draws *Ask this review* into (DEV-1333), and not at all on the lists or Rules —
   * `docs/design.md`'s table. The layout alone holds the column and nothing in it.
   */
  it('draws the conversation column on a review and nowhere else', async () => {
    const onReview = await shown(Layout, { route: '/reviews/17' })
    expect(onReview.find('#conversation.shell-conversation').exists()).toBe(true)
    expect(onReview.find('#conversation').attributes('aria-label')).toBe('Ask this review')
    const onList = await shown(Layout, { route: '/' })
    expect(onList.find('.shell-conversation').exists()).toBe(false)
    const onRules = await shown(Layout, { route: '/rules' })
    expect(onRules.find('.shell-conversation').exists()).toBe(false)
  })

  it('puts the sidebar behind a menu button that says whether it is open', async () => {
    const page = await shown(Layout)
    const menu = page.find('button.menu')
    expect(menu.attributes('aria-controls')).toBe('sidebar')
    expect(menu.attributes('aria-expanded')).toBe('false')
    await menu.trigger('click')
    expect(menu.attributes('aria-expanded')).toBe('true')
    expect(page.find('.shell').classes()).toContain('shell--menu-open')
  })

  it('closes the menu on Escape', async () => {
    const page = await shown(Layout, { attachTo: document.body })
    await page.find('button.menu').trigger('click')
    expect(page.find('.shell').classes()).toContain('shell--menu-open')
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    await page.vm.$nextTick()
    expect(page.find('.shell').classes()).not.toContain('shell--menu-open')
    page.unmount()
  })

  /*
   * **The marker is on every screen at every width** (#86's self-review, F3): the sidebar's
   * foot is behind the menu under 700px, so the bar there carries it too.
   */
  it('carries the sample-data marker in the phone bar as well as the sidebar', async () => {
    const page = await shown(Layout)
    expect(page.find('.topbar').text()).toContain('Sample data')
    expect(page.find('#sidebar').text()).toContain('Sample data')
  })

  /*
   * **No serif anywhere but the wordmark** — DEV-1323, and Patrick on 21 November 2026.
   * Read off every stylesheet the app has, because jsdom computes no styles: the face is
   * reachable only through `--rd-font-wordmark`, which only the wordmark uses, and no rule
   * names a serif face of its own. `web/e2e/shell.spec.ts` asks the browser the same
   * question of every element on every page.
   */
  it('sets the wordmark, and nothing else, in the serif', async () => {
    const page = await shown(Layout)
    expect(page.find('#sidebar .wordmark').text()).toBe('Review Desk')

    const sources = readdirSync(resolve('app'), { recursive: true, encoding: 'utf8' })
      .filter(name => /\.(vue|css)$/.test(name))
      .map(name => ({ name, text: readFileSync(resolve('app', name), 'utf8') }))
    expect(sources.length).toBeGreaterThan(40)

    const usesWordmark = sources
      .filter(file => /var\(--rd-font-wordmark\)/.test(file.text))
      .map(file => file.name)
    expect(usesWordmark).toEqual(['components/AppSidebar.vue'])
    expect(readFileSync(resolve('app/components/AppSidebar.vue'), 'utf8')
      .match(/var\(--rd-font-wordmark\)/g)).toHaveLength(1)

    const namesASerif = sources
      .filter(file => file.name !== 'assets/css/tokens.css')
      .filter(file => /font-family:[^;]*(serif|Newsreader|georgia)/i.test(
        file.text.replace(/sans-serif/gi, '')))
      .map(file => file.name)
    expect(namesASerif).toEqual([])
  })
})

describe('the queue', () => {
  beforeEach(async () => {
    await resetDesk()
  })

  /*
   * **The defect DEV-876 names, and the fixture that has it.** Review 17 is
   * `acme/portal#412`: its brief is unconfirmed, its session wrote a draft anyway, and it
   * is therefore in two of the Inbox's five arrays at once. The screen this replaces drew
   * one group per array and showed it twice.
   */
  it('shows one row for a review with two pending actions', async () => {
    const page = await shown(Inbox)
    const rows = page.findAll('.row')
    const forFour12 = rows.filter(row => row.text().includes('#412'))
    expect(forFour12).toHaveLength(1)
  })

  it('shows that row’s next action, and says what is behind it', async () => {
    const page = await shown(Inbox)
    const row = page.findAll('.row').find(one => one.text().includes('#412'))!
    /* Layer 2 comes before layer 6, so the brief is the next thing the developer does. */
    expect(row.text()).toContain('Brief ready')
    expect(row.text()).toContain('nothing posts until you confirm')
    expect(row.text()).toContain('Read the brief')
    /* And the thing that is not the next action is still on the row, not lost. */
    expect(row.text()).toContain('a draft is ready behind it')
    expect(row.text()).not.toContain('Read and sign off')
  })

  it('leads with how many pull requests need the developer, counting each once', async () => {
    const page = await shown(Inbox)
    /*
     * **The heading counts the rows it draws, and the assertion is that identity rather
     * than a number.** DEV-957's comment: "The queue heading counts pull requests, not
     * rounds" — Patrick's screen read "12 reviews need you" over a list naming #2316
     * twice, #2372 twice and #2350 at least twice. Taken from the rows, the claim survives
     * a fixture being added, which is what a literal here does not: this number moved
     * three times in two issues.
     */
    const drawn = needsYouRows(page)
    expect(drawn.length, 'the Needs you group has rows').toBeGreaterThan(0)
    expect(tabCount(page, 'Waiting on you')).toBe(drawn.length)
    const withAgent = page.findAll('section').find(one => one.text().startsWith('With the agent'))
    expect(withAgent!.findAll('.queue-line')).toHaveLength(2)
    expect(tabCount(page, 'Your own')).toBe(2)

    /*
     * **And each pull request once**, which is the half the number alone cannot say: five
     * rows and five pull requests is the same count as five rows and three pull requests.
     * #412 is the one that earns it — a brief to confirm *and* a draft to approve.
     */
    const numbers = drawn.map(row => row.text().match(/#(\d+)/)?.[1])
    expect(numbers.filter(Boolean)).toHaveLength(drawn.length)
    expect(new Set(numbers).size, 'no pull request twice').toBe(numbers.length)
    expect(numbers).toContain('412')
  })

  it('draws one row for a pull request with two unposted rounds', async () => {
    /*
     * **`globex/portal#2316`, which is Patrick's own record from DEV-957's comment**: rounds 1
     * and 2, both "Draft ready", two rows. Round 1's draft can never be the review that
     * posts, so the store no longer offers it and one row is left — round 2's, which is
     * where its link goes.
     */
    const page = await shown(Inbox)
    const rows = needsYouRows(page).filter(row => row.text().includes('#2316'))
    expect(rows, 'one row for #2316').toHaveLength(1)
    expect(rows[0]!.text()).toContain('round 2')
    expect(rows[0]!.find('.row').attributes('href')).toBe('/reviews/61')
  })

  it('draws one row for a pull request whose posted round was replied to', async () => {
    /*
     * **`globex/portal#2372`**, which drew two rows: its posted round 1, where the author had
     * replied, and its round 2 draft. One row now, numbered for round 2 — and the reply is
     * still on it, with the round it was left on, because the author answering is a real
     * thing the developer has to read and the row it is drawn on is numbered differently.
     */
    const page = await shown(Inbox)
    const rows = needsYouRows(page).filter(row => row.text().includes('#2372'))
    expect(rows, 'one row for #2372').toHaveLength(1)
    expect(rows[0]!.text()).toContain('round 2')
    expect(rows[0]!.text()).toContain('the author has replied to round 1')
  })

  it('keeps the newest round’s reply when two rounds have author activity', async () => {
    /*
     * **The one inbox query with no newest-round restriction**, deliberately — a reply on a
     * posted round is a real thing the developer has to read — so a pull request can be in
     * `author_replies` twice. The merge took whichever arrived last, which the store serves
     * newest id *first*, so the row held the **older** round's events and, through the row's
     * age, the older round's time. Nothing said the newer one had been dropped. Found by a
     * review of this branch.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map((detail) => {
        /* An outcome on round 2 of #2372, beside the one its round 1 already carries. */
        if (detail.review.id !== 63) return detail
        return {
          ...detail,
          outcomes: [{
            id: 9100,
            review_id: 63,
            finding_seq: 1,
            finding_key: 'F1',
            kind: 'code_changed_after',
            actor: 'harvester',
            occurred_at: '2026-10-13T06:00:00Z',
            detail: null,
          }],
        }
      }) as typeof source.reviews,
    })

    const page = await shown(Inbox)
    const row = needsYouRows(page).find(one => one.text().includes('#2372'))
    expect(row, 'one row for #2372').toBeDefined()
    /*
     * Round 2 is the row's own round, so its reply is the row's reply — and the row says
     * nothing about an earlier round, because the reply it holds is this round's.
     */
    expect(row!.text()).toContain('round 2')
    expect(row!.text()).not.toContain('replied to round 1')
  })

  it('says the newest round’s session on a row a session is working two rounds of', async () => {
    /*
     * **Which round's session the row describes.** `reviews_in_progress` has no newest-round
     * restriction and serves newest id first, so joining it with a plain assignment left the
     * row holding the *oldest* round's item — and the row then printed "a session is on step
     * 4 of 7" about round 1 under a number saying round 2. Keyed on the review it could not
     * happen; keying on the pull request is what made it possible. Found by a review of this
     * branch.
     */
    const source = loadSource()
    const running = (id: number, number: number, detail: string) => ({
      number,
      name: number === 4 ? ('solution_map' as const) : ('code_review' as const),
      state: 'running' as const,
      detail,
      updated_at: '2026-10-13T06:00:00Z',
      review_id: id,
    })
    await resetDesk({
      reviews: source.reviews.map((detail) => {
        /* Round 1 on step 4, round 2 on step 5 — two different sessions, two steps. */
        if (detail.review.id === 60) {
          return { ...detail, layers: detail.layers.map(layer =>
            layer.number === 4 ? { ...layer, ...running(60, 4, 'solution map') } : layer) }
        }
        if (detail.review.id === 61) {
          return { ...detail, layers: detail.layers.map(layer =>
            layer.number === 5 ? { ...layer, ...running(61, 5, 'code review') } : layer) }
        }
        return detail
      }) as typeof source.reviews,
    })

    const page = await shown(Inbox)
    const row = needsYouRows(page).find(one => one.text().includes('#2316'))
    expect(row, 'one row for #2316').toBeDefined()
    expect(row!.text(), 'the round the row is about').toContain('round 2')
    expect(row!.text(), 'and that round’s session').toContain('step 5 of 7')
    expect(row!.text(), 'not the older round’s').not.toContain('step 4 of 7')
  })

  it('says nothing about a session on a round the row is not about', async () => {
    /*
     * **The other direction, and the one the first fix for this could not answer.** It took
     * the highest review id, which is a guess at the newest round; a session running on an
     * *older* round only — round 2's own work finished, round 1's never did — would still
     * have been drawn on round 2's row. `InboxInProgressItem` carries a round now, so the
     * row says nothing rather than something about the wrong round. Found by a review of
     * this branch.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map((detail) => {
        if (detail.review.id !== 60) return detail
        return { ...detail, layers: detail.layers.map(layer =>
          layer.number === 4
            ? { ...layer, state: 'running' as const, detail: 'solution map' }
            : layer) }
      }) as typeof source.reviews,
    })

    const page = await shown(Inbox)
    const row = needsYouRows(page).find(one => one.text().includes('#2316'))
    expect(row, 'one row for #2316').toBeDefined()
    expect(row!.text()).toContain('round 2')
    expect(row!.text(), 'round 1’s session is not this row’s').not.toContain('step 4 of 7')
  })

  it('draws one row for a pull request a session is working two rounds of', async () => {
    /*
     * `reviews_in_progress` asks only whether a layer is `running` and says nothing about
     * which round — the group's own comment says so — so two rounds of one pull request can
     * both be in it. "With the agent" drew them as two rows and its note counted rounds,
     * which is the defect this issue names, in the one group the needs-you merge does not
     * reach. Found by a review of this branch.
     */
    const source = loadSource()
    const running = (id: number) => ({
      number: 5,
      name: 'code_review' as const,
      state: 'running' as const,
      detail: 'code review',
      updated_at: '2026-10-13T06:00:00Z',
      review_id: id,
    })
    const twoRounds = [60, 61]
    await resetDesk({
      reviews: source.reviews.map((detail) => {
        /* Rounds 1 and 2 of #2316, each with a layer running. */
        if (!twoRounds.includes(detail.review.id)) return detail
        return {
          ...detail,
          brief: null,
          draft_status: null,
          layers: detail.layers.map(layer =>
            layer.number === 5 ? { ...layer, ...running(detail.review.id) } : layer),
        }
      }) as typeof source.reviews,
      /*
       * **And no draft on either**, or they are waiting on the developer and the merge
       * above subtracts them from this group before it can be measured. What is being
       * measured is the group's own deduplication.
       */
      drafts: source.drafts.filter(one => !twoRounds.includes(one.draft.review_id)),
    })

    const page = await shown(Inbox)
    const group = page.findAll('section').find(one => one.text().startsWith('With the agent'))
    expect(group, 'the With the agent group is on the page').toBeDefined()
    expect(
      group!.findAll('.queue-line').filter(one => one.text().includes('#2316')),
      'one row for two rounds',
    ).toHaveLength(1)
  })

  it('takes the row’s ticket from the newest round that offered one', async () => {
    /*
     * **The guard's own blind spot, found by a review of the commit that added it.** It
     * asked whether the *row's* round differed, and `row.round` is set only by
     * `drafts_to_approve` — so a row made by a brief has none, the guard never fired, and an
     * older round's reply decided the ticket. The question is which round the ticket came
     * from.
     *
     * The shape: #2372's round 2 has an unconfirmed brief (so it is in `briefs_to_confirm`,
     * which carries no round) and round 1 is posted with the author's reply on it. The two
     * rounds are given different tickets here, which is what makes the fault visible — on
     * the real record they are usually the same, which is why it was invisible.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map((detail) => {
        if (detail.review.id === 62) {
          /* Round 1: posted, replied to, and carrying the *old* ticket. */
          return { ...detail, review: {
            ...detail.review,
            ticket_id: 'DEV-OLD',
            ticket_url: 'https://linear.app/deverge/issue/DEV-OLD',
          } }
        }
        if (detail.review.id === 63) {
          /* Round 2: the row's own round, with a brief waiting and the current ticket. */
          return {
            ...detail,
            review: { ...detail.review, ticket_id: 'DEV-NEW' },
            brief: {
              review_id: 63,
              problem: 'A shop discount survives the move to the wholesale counter.',
              diagram: null,
              options: [],
              approach_verdict: null,
              provenance: 'from the ticket and the code',
              confirmed: false,
              confirmed_at: null,
              confirmation_required: true,
              confirmation_not_required_because: null,
              updated_at: '2026-10-12T16:10:00Z',
            },
          }
        }
        return detail
      }) as typeof source.reviews,
      /* No draft on round 2, so the row's own round is unknown — the case that failed. */
      drafts: source.drafts.filter(one => one.draft.review_id !== 63),
    })

    const page = await shown(Inbox)
    const row = needsYouRows(page).find(one => one.text().includes('#2372'))
    expect(row, 'one row for #2372').toBeDefined()
    expect(row!.text(), 'the newer round’s ticket').toContain('DEV-NEW')
    expect(row!.text(), 'and not the posted round’s').not.toContain('DEV-OLD')
  })

  it('drops the author’s figures rather than showing a newer round’s on an older row', async () => {
    /*
     * **The join that could attach the wrong round's measurement.**
     * `posted_awaiting_author` serves a pull request's newest round only, which rules out
     * attaching an older round's posting to a newer row — and not the reverse. A row's
     * round comes from the three slotting arrays, and `author_replies` has no newest-round
     * restriction, so a pull request whose round 1 was posted and replied to and whose
     * round 2 is posted with nothing back yet draws one row numbered round 1 and took round
     * 2's counts. The row then read "The author replied to F1 · No reply yet". Found by a
     * review of this branch.
     *
     * Dropping the figures is the right failure: a measurement about the wrong round is
     * worse than none.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map((detail) => {
        /*
         * **Round 1's reply, moved to after round 2 opened.** The fixture records it at
         * `2026-10-12T08:15:00Z` and round 2 opened at `2026-10-12T16:10:00Z`, so as the
         * fixture stands DEV-990 reads round 2's own session as having answered it. This
         * row is about where a live reply's measurement comes from, so the reply has to be
         * one that is still waiting: an answer the next round was never open to read.
         */
        if (detail.review.id === 62) {
          return {
            ...detail,
            outcomes: detail.outcomes.map(outcome => ({
              ...outcome,
              occurred_at: '2026-10-12T18:00:00Z',
            })),
          }
        }
        /* Round 2 of #2372: posted, nothing back, and nothing waiting on the developer. */
        if (detail.review.id !== 63) return detail
        return {
          ...detail,
          review: { ...detail.review, github_review_id: 'PRR_globex2372r2' },
          brief: null,
        }
      }) as typeof source.reviews,
      /* No draft on round 2, so only round 1's reply can give the row its round. */
      drafts: source.drafts.filter(one => one.draft.review_id !== 63),
    })

    const page = await shown(Inbox)
    const row = needsYouRows(page).find(one => one.text().includes('#2372'))
    expect(row, 'one row for #2372').toBeDefined()
    /*
     * **"replied to round 1", not "round 1".** The looser assertion passed from either the
     * row's own number or the reply's annotation, so it could not tell the two apart — and
     * `not.toContain('No reply yet')` passed over a row carrying the wrong round's
     * measurement, because `authorResponseLabel` words an unharvested review "Not harvested
     * yet". Both named by a review of DEV-983's fourth fix batch.
     */
    expect(row!.text(), 'the round the reply is on, said as such').toContain('replied to round 1')
    expect(row!.text()).toContain('The author replied to')
    for (const measurement of ['No reply yet', 'Not harvested yet']) {
      expect(row!.text(), 'and no measurement about another round').not.toContain(measurement)
    }
  })

  it('draws no row for any round of a merged pull request', async () => {
    /*
     * **The four rounds of `globex/portal#2350`**, one posted and three not, on a pull request
     * that merged on 11 October. Five of the ten drafts in Patrick's "drafts to approve"
     * were rounds like these, and none of them could ever be posted.
     */
    const page = await shown(Inbox)
    expect(page.text(), 'no group draws a merged pull request').not.toContain('#2350')
  })

  it('draws the sidebar’s groups as tabs, and says when one holds nothing', async () => {
    const page = await shown(Inbox)
    /*
     * **The groups are tabs now** (DEV-1325, S1), under the sidebar's words, and every tab
     * is drawn whether it holds rows or not — its count says how many, and nought is an
     * answer. The board's *With the agent* is a group inside *Being reviewed*.
     */
    const tabs = page.findAll('[role="tab"]').map(tab => tab.text().replace(/\d+$/, ''))
    expect(tabs).toEqual([
      'Waiting on you',
      'Being reviewed',
      'Waiting on the author',
      'Your own',
      'Done',
      'Every review',
    ])
    expect(page.text()).toContain('With the agent')

    /* With no own pull requests, the tab says nought and its panel says so in words. */
    await resetDesk({ own_prs: [] })
    const fewer = await shown(Inbox)
    expect(tabCount(fewer, 'Your own')).toBe(0)
    expect(fewer.text()).toContain('None of your own pull requests is waiting for a reviewer.')
  })

  /*
   * **The group the board drew and nothing could fill.** It said "Not measured yet" with
   * the reason beside it until DEV-930 gave `GET /inbox` a group for a posted review whose
   * pull request is still open. The words are gone because the absence is.
   */
  it('lists the posted reviews waiting on their author, and no longer says they are unmeasured', async () => {
    const page = await shown(Inbox)
    const text = page.text()
    expect(text).toContain('Waiting on the author')
    expect(text).not.toContain('Not measured yet')
    expect(text).not.toContain('serves no group for a posted review awaiting a reply')

    /* Review 43: posted, pull request open, and nothing has read it back. */
    const row = page.findAll('.row').find(one => one.text().includes('#403'))!
    expect(row, 'the posted review has a row').toBeDefined()
    expect(row.text()).toContain('Posted as Comment')
    expect(row.text()).toContain('Not read back from GitHub yet')
    expect(row.attributes('href')).toBe('/reviews/43')

    /*
     * **And the pull request's state on the row's own pull-request line**, which is where
     * it moved to on 16 October 2026: the status cell is what came back from the author,
     * and whether the pull request is still open is a fact about the pull request. Found on
     * the whole line rather than on `.row`, because that line is a sibling of the anchor.
     */
    const line = page.findAll('.queue-line').find(one => one.text().includes('#403'))!
    expect(line.find('.meta-text').text()).toContain('state not established')
  })

  /*
   * **One row per review, across groups as well as within them.** Review 12 is posted with
   * its pull request open, so `GET /inbox` serves it in the posted group — and its author
   * has replied, so it is also under "Needs you". Drawing it in both is the defect DEV-876
   * exists to prevent, so the group leaves it out and says it did.
   */
  it('draws a posted review whose author has replied once, under Needs you', async () => {
    const page = await shown(Inbox)
    const forThreeNineEight = page.findAll('.row').filter(row => row.text().includes('#398'))
    expect(forThreeNineEight).toHaveLength(1)
    expect(forThreeNineEight[0]!.text()).toContain('The author replied')

    /*
     * And the group says where it went, so its count cannot read as the whole truth.
     * "drawn above" rather than a named group: the subtraction also removes reviews a
     * session is working on, which is not something the author has done.
     */
    expect(page.text()).toContain('1 more is posted and is under an earlier tab')
  })

  /*
   * And the figures about the author's response are on the row that is *about* the author's
   * response. They would otherwise be drawn nowhere: a review only leaves the posted group
   * when something has come back on it, which is exactly when the figures are non-zero.
   */
  it('puts what came back on the row that says the author replied', async () => {
    const page = await shown(Inbox)
    const row = page.findAll('.row').find(one => one.text().includes('#398'))!
    expect(row.text()).toContain('2 replies')
    expect(row.text()).toContain('1 thread resolved')
    expect(row.text()).toContain('1 finding with code changed since')
  })

  /**
   * **The row's button says what the outcome was, not always "Read the reply".**
   *
   * The group is built from outcomes by the author *or the harvester*, and `events[0]` is
   * whichever is first by finding number then time — so a `code_changed_after` heads the
   * row whenever the author pushed a fix and wrote nothing. The heading was worded from the
   * kind and the button was not, so the row read "The code under F1 changed · Read the
   * reply", offering an act that did not happen.
   */
  it('offers what the outcome really was, not a reply that was never written', async () => {
    const source = loadSource()
    const twelve = source.reviews.find(one => one.review.id === 12)!
    const changed = twelve.outcomes.find(one => one.kind === 'code_changed_after')!
    await resetDesk({
      reviews: source.reviews.map(one =>
        one.review.id === 12 ? { ...one, outcomes: [changed] } : one),
    })

    const page = await shown(Inbox)
    const row = page.findAll('.row').find(one => one.text().includes('#398'))!
    expect(row.text()).toContain('The code under F1 changed')
    expect(row.text()).toContain('See what changed')
    expect(row.text()).not.toContain('Read the reply')
  })

  /*
   * **The same rule, one group earlier.** Review 12 is posted, its author has replied, and
   * a session is back on its code review step working those replies — so `GET /inbox`
   * serves it in `author_replies` *and* in `in_progress`. One row, under "Needs you", with
   * what the other group would have said about the session on it; and "With the agent"
   * says it held one back rather than quietly counting one fewer.
   *
   * **It was the harvest step that put it in both groups until DEV-933.** A harvest now
   * sets step 7 `running` for as long as the pull request stays open, and
   * `reviews_in_progress` leaves step 7 out for that reason — otherwise every posted
   * review would sit under "with the agent" for weeks. So the shape this rule needs is a
   * session on a step of its own, which is the step a review goes back to when the author
   * has replied.
   */
  it('draws a review that needs you and has a session running once, saying both', async () => {
    const page = await shown(Inbox)
    const rows = page.findAll('.row').filter(row => row.text().includes('#398'))
    expect(rows).toHaveLength(1)
    expect(rows[0]!.text()).toContain('The author replied')
    expect(rows[0]!.text()).toContain('a session is on step 5 of 7')
    expect(page.text()).toContain('1 more is with the agent and is under an earlier tab')
  })

  it('shows which layer each running session is on, in words', async () => {
    /*
     * **In words, and it was a bar and words.** S1's status cell is the state word and one
     * line of facts (DEV-1325), so the seven-segment bar's figure is said on that line —
     * "step 5 of 7" — beside the step's name, which the bar's label also said.
     */
    const page = await shown(Inbox)
    const section = page.findAll('section').find(one => one.text().startsWith('With the agent'))!
    const facts = section.findAll('.what-detail').map(one => one.text())
    expect(facts).toHaveLength(2)
    expect(facts.some(line => line.startsWith('Code review') && line.includes('step 5 of 7')))
      .toBe(true)
  })

  it('says what it knows about each session, and how long the record has been silent', async () => {
    // **"Session state unknown" was what this row said until DEV-890**, on every review,
    // because Allele owns session liveness and tells Review Desk nothing. What the record
    // holds is when anything last wrote to the review, and that is what the row says now
    // — while an answer from Allele, when there is one, still outranks it.
    const page = await shown(Inbox)
    expect(page.text()).toContain('Session running')
    expect(page.text()).toContain('Last activity')
    expect(page.text()).not.toContain('Session state unknown')
  })

  it('says how long each review has been in the state it is in', async () => {
    const page = await shown(Inbox)
    /* Beside the step the session is on: "Code review · 2 days 1 hr". */
    expect(page.text()).toMatch(/Code review\s+·\s+\d/)
  })

  it('says a row has no recorded time rather than inventing one', async () => {
    const page = await shown(Inbox)
    /*
     * A pull request nothing has dated. The three rows that said this before DEV-890 — a
     * draft waiting, an author's reply and a running session — have a time now, and that
     * is asserted above; what is asserted here is that a row with nothing still says so
     * rather than drawing a nought.
     */
    expect(page.text()).toContain('no time recorded')
    expect(page.text()).toContain('and the rows with no recorded time last')
  })

  it('filters by repository, and each tab carries the rows it would show', async () => {
    const page = await shown(Inbox)
    const tabs = page.findAll('[role="radiogroup"] [role="radio"]').map(tab => tab.text())
    expect(tabs[0]).toBe('All repositories')
    /*
     * Seven on portal, not six: review 43 is posted with its pull request open, so it is a
     * row under "Waiting on the author" and the chip counts it. A chip whose number does
     * not match the rows pressing it shows is worse than no chip.
     *
     * **Eight since DEV-994**, and the eighth is review 70 under "Requested, not started".
     * It is the same rule one group further down: the chip has to count every row the page
     * draws for that repository, and a group left out of this tally would have put its rows
     * on the page and out of the picker's reach.
     *
     * **Four on billing-api since DEV-996**, and the fourth is a row with no review behind
     * it at all: `#104`, a review GitHub asked for that no session has started. The chip
     * counts rows rather than reviews, which is what lets it count that one — and a
     * repository whose only row were a request would otherwise have rows on the page and
     * no chip to reach them by.
     */
    expect(tabs).toContain('acme/portal· 8')
    expect(tabs).toContain('acme/billing-api· 4')

    const billing = page
      .findAll('[role="radio"]')
      .find(tab => tab.text().startsWith('acme/billing-api'))!
    await billing.trigger('click')
    await settle(page)

    expect(tabCount(page, 'Waiting on you')).toBe(1)
    expect(page.text()).not.toContain('#412')
    expect(page.text()).toContain('#88')
  })

  /*
   * **One title face down the whole list**, which is the change of 16 October 2026 and the
   * design pass's own words: "Titles switch between serif (Needs you) and sans (everything
   * else) on the same list." A needs-you title was `rd-display-row`, Newsreader at 21px,
   * and every other group's was the sans — so one column of titles was drawn in two shapes
   * for no difference a reader could act on.
   *
   * JetBrains Mono for a pull request's number stays: that is a different *kind* of thing
   * and the face says so. Asserted on the elements rather than on the stylesheet, because
   * what matters is which words wear which face.
   */
  it('sets every row’s title in one face, and its number in the mono one', async () => {
    const page = await shown(Inbox)
    const row = page.findAll('.row').find(one => one.text().includes('#412'))!
    expect(row.find('.title').text()).toBe('Retry failed webhook deliveries')
    expect(row.find('.title').classes(), 'emphasised, not reset in another face')
      .toContain('title--emphasis')
    expect(row.findAll('.rd-display-row'), 'no serif on a row').toHaveLength(0)
    expect(row.find('.pr').classes()).toContain('rd-mono')
    expect(row.find('.pr').text()).toBe('#412')

    /*
     * **And a row in a quieter group wears the same class, without the emphasis.** The
     * difference between the groups is weight and size now; it was the typeface.
     */
    const quiet = page.findAll('.row').find(one => one.text().includes('Read the review'))
    expect(quiet?.find('.title').classes()).not.toContain('title--emphasis')
  })

  it('has a labelled field for starting a review', async () => {
    const page = await shown(Inbox)
    const field = page.find('input#start')
    expect(field.exists()).toBe(true)
    expect(page.find('label[for="start"]').text())
      .toBe('Find a pull request, or paste a link to review one')
  })

  it('refuses a link that is not a pull request, and says what it wanted', async () => {
    const page = await shown(Inbox)
    await page.find('input#start').setValue('nonsense')
    await page.find('.go').trigger('click')
    await settle(page)

    expect(page.text()).toContain('Paste a link like github.com/acme/portal/pull/412.')
    expect(page.text()).toContain('Accepted: a pull request link')
    /* A refused link is the developer's typing, so the field says so rather than a box. */
    expect(page.find('.shell--refused').exists()).toBe(true)
    expect(page.find('.notice--blocked').exists()).toBe(false)
  })

  it('says differently when GitHub could not be read, and names the fix', async () => {
    await resetDesk({ github_available: false })
    const page = await shown(Inbox)
    await page.find('input#start').setValue('https://github.com/acme/portal/pull/501')
    await page.find('.go').trigger('click')
    await settle(page)

    expect(page.text()).toContain('gh auth login')
    /* The link stays in the field: nothing is wrong with it, so retyping it is waste. */
    expect((page.find('input#start').element as HTMLInputElement).value).toBe(
      'https://github.com/acme/portal/pull/501',
    )
  })

  it('links a pull request of the developer’s own out to GitHub rather than writing to it', async () => {
    const page = await shown(Inbox)
    /*
     * **Found by where it goes, which is the claim.** It was "the first GitHub link" until
     * DEV-936 put one on every row above it, then "the link that says Open on GitHub"
     * until DEV-996 gave that same wording to a request row — whose own destination is
     * *also* its pull request, and rightly so. The claim has always been that this row
     * goes to this pull request, so that is what is matched on; the action cell is
     * asserted below, where it is a fact about the row rather than a way of finding it.
     */
    const out = page
      .findAll('a')
      .find(link => link.attributes('href') === 'https://github.com/acme/portal/pull/415')
    expect(out).toBeDefined()
    expect(out!.attributes('href')).toBe('https://github.com/acme/portal/pull/415')
    expect(out!.attributes('rel')).toContain('noopener')
    expect(out!.text()).toContain('Open on GitHub')
  })

  it('merges a review out of the queue once its brief is confirmed', async () => {
    const page = await shown(Inbox)
    expect(page.text()).toContain('Brief ready')

    /*
     * Confirmed from the data layer rather than from this screen, which has no control for
     * it — and then the screen re-reads itself, because a write refreshes every open read.
     */
    const before = needsYouRows(page).length
    await useReviewDesk().confirmBrief(17)
    await settle(page)

    expect(page.text()).not.toContain('Brief ready')
    /*
     * **The same rows as before, which is the claim** — #412's next action is now the draft
     * its session had written, so the row stays and only its words change. Read from before
     * and after rather than written as a number, for the reason the heading test gives.
     */
    expect(needsYouRows(page)).toHaveLength(before)
    const row = page.findAll('.row').find(one => one.text().includes('#412'))!
    expect(row.text()).toContain('Draft ready')
    expect(row.text()).toContain('Read and sign off')
    expect(page.findAll('.row').filter(one => one.text().includes('#412'))).toHaveLength(1)
    /*
     * **And it still goes to the review, not to the draft.** Patrick, on a review:
     * "when we click a review, we want to go to the review, not to the draft." In a
     * page-per-step review the review starts at Understand, and the draft is one click
     * along the trail — which is also the click that walks past the alternatives and the
     * solution on the way.
     */
    expect(row.attributes('href')).toBe('/reviews/17')
  })

  it('opens Understand, whatever the row is waiting for', async () => {
    const page = await shown(Inbox)

    /*
     * **Every row, whatever it is waiting for.** A brief to confirm, a draft to sign off
     * and an author's reply are three different steps, and all three land on Understand:
     * the trail is what says which step is waiting, and it says it about all seven at once
     * where a destination could only say it about one.
     */
    const brief = page.findAll('.row').find(one => one.text().includes('Brief ready'))!
    expect(brief.attributes('href')).toBe('/reviews/17')

    const reply = page.findAll('.row').find(one => one.text().includes('The author replied'))
    expect(reply, 'the fixtures hold a review whose only waiting thing is a reply').toBeTruthy()
    expect(reply!.attributes('href')).toMatch(/^\/reviews\/\d+$/)

    /*
     * And no row anywhere goes anywhere else. Asserted over every row rather than as a
     * predicate that could pass on an empty list.
     */
    const everywhere = page
      .findAll('.row')
      .map(one => one.attributes('href'))
      .filter((href): href is string => href != null)
      .filter(href => href.startsWith('/reviews/'))
    expect(everywhere.length).toBeGreaterThan(2)
    for (const href of everywhere) expect(href).toMatch(/^\/reviews\/\d+$/)
  })

  /*
   * **The tabs, since DEV-1324**, which replaced the trail as the way between a review's
   * pages: the draft carries all five, Overview first.
   */
  it('leaves a way back from the draft, which is the tabs themselves', async () => {
    /*
     * **The back link is gone, because the trail replaced it.** It existed because steps 5
     * and 6 landed on two screens that carried no trail of their own, so the queue — which
     * lands every row on Understand — would otherwise have led somewhere you could not
     * leave. Both of those screens are inside the shell now: the draft is step 6 and the
     * one-page review is a redirect. A link saying "back to the review" beside a trail
     * whose first step is the review would be the same door twice.
     */
    const screen = await shown(DraftPreview, { route: '/reviews/17/draft' })
    const trail = screen.findAll('.tabs a').map(one => one.attributes('href'))
    expect(trail, 'the draft carries the tabs').toContain('/reviews/17')
    expect(trail).toContain('/reviews/17/findings')
    expect(
      screen.findAll('a').some(one => /^Back to /.test(one.text())),
      'and no back link beside it',
    ).toBe(false)

    /*
     * **And DEV-936's first criterion on step 6**, which names each of the six pages. The
     * header is `ReviewStepPage`'s and is tested there; each page a spec already mounts
     * says it for itself rather than inheriting the claim from the component. Review 17
     * holds a ticket address, so both links are here.
     */
    const out = screen.findAll('[data-testid="review-header"] a.header-out').map(one => one.attributes('href'))
    expect(out).toEqual([
      'https://github.com/acme/portal/pull/412',
      'https://linear.app/acme/issue/ABC-231',
    ])
  })

  it('has no Reviews item, and every Every review row opens a review', async () => {
    /*
     * **The nav item changed kind in DEV-930 and the rule it was asserting did not.** It
     * used to point at whichever review was waiting, so the thing being checked was that
     * it landed on Understand rather than on the findings — DEV-885's rule. It points at
     * the list now, and the rule moves to the list's rows: a review is still read from
     * Understand, which is where a review starts.
     */
    /*
     * **And there is no Reviews item any more**: the list is the *Every review* view of
     * Pull requests (DEV-1325), and `/reviews` redirects there.
     */
    const layout = await shown(Layout)
    expect(layout.findAll('nav a').map(one => one.text())).not.toContain('Reviews')

    const page = await shown(Reviews)
    /*
     * **Scoped to a queue row's wrapper**, not every `.row` on the page. `.row` belongs to
     * `QueueRow`, `OpenRow`, `DeskTable`, `FlowDiagram` and two pages, and this assertion
     * reads `href` off every match — so the first non-anchor `.row` to reach this screen
     * would throw for a reason with nothing to do with the rule being asserted. The same
     * unscoped-shared-selector shape as the `.line` rename in `QueueRow.vue`, which that
     * component's comment states as a rule; this one fails loudly rather than passing
     * wrongly, which is why it is a narrower problem and still worth not having.
     */
    const rows = page.findAll('.queue-line .row')
    expect(rows.length).toBeGreaterThan(0)
    for (const row of rows) {
      expect(row.attributes('href')).toMatch(/^\/reviews\/\d+$/)
    }
  })

  /**
   * The rows of the "Needs you" group, and only that group's.
   *
   * `page.findAll('.queue-line')` is every row on the screen — needs-you, with the agent,
   * waiting on the author, and the developer's own pull requests — so a count taken from it
   * would answer a different question from the heading's. The group's own `DeskSection` is
   * the scope.
   */
  function needsYouRows(page: VueWrapper) {
    const group = page.findAll('section').find(one => one.text().startsWith('Waiting on you'))
    expect(group, 'the Needs you group is on the page').toBeDefined()
    return group!.findAll('.queue-line')
  }

  /* ------------- The two ways out of a row (DEV-936) ------------- */

  /**
   * The links beside a row, and the row they are beside.
   *
   * Found by the row's wrapper rather than by `.row`, because the point of the assertion
   * below is that they are **not** inside the row. `.queue-line` and not `.line`: two other
   * components have a `.line`, and this locator is not scoped to one component.
   */
  function lines(page: VueWrapper) {
    return page.findAll('.queue-line').map(line => ({
      row: line.find('.row'),
      /*
       * **The repository line, which left the anchor in DEV-957.** The links moved into it
       * — "it belongs inline with the repository and ticket line under the title" — and the
       * line had to leave `.row` to take them: an anchor inside an anchor is the thing the
       * component's own note forbids. So a test asking what the row *says* about its
       * repository, its round or its ticket asks this, and one asking where the row *goes*
       * asks `row`.
       */
      meta: line.find('.row-meta'),
      out: line.findAll('.row-out-link'),
      /* Everything on the line, for an assertion that does not care which half said it. */
      text: () => line.text(),
    }))
  }

  it('carries a pull request link and a ticket link on a queue row', async () => {
    const page = await shown(Inbox)
    /* Review 17 is `acme/portal#412`, ticket ABC-231, and the record holds its address. */
    const first = lines(page).find(line => line.row.text().includes('#412'))
    expect(first, 'the needs-you row for #412').toBeDefined()

    const [pull, ticket] = first!.out
    expect(pull!.attributes('href')).toBe('https://github.com/acme/portal/pull/412')
    expect(pull!.text()).toContain('GitHub')
    expect(ticket!.attributes('href')).toBe('https://linear.app/acme/issue/ABC-231')
    expect(ticket!.text()).toContain('ABC-231')

    for (const link of [pull!, ticket!]) {
      expect(link.attributes('target')).toBe('_blank')
      expect(link.attributes('rel')).toBe('noopener noreferrer')
      expect(link.find('.rd-visually-hidden').text()).toContain('opens in a new tab')
    }
  })

  it('keeps the ticket link on a row whose brief has been confirmed', async () => {
    /*
     * **The defect this is a regression test for.** The ticket and its address were served
     * on `briefs_to_confirm` alone, and the queue reads one row per review — so the moment
     * review 17's brief was confirmed, its row moved to being about the draft, the brief
     * item went away, and the ticket link went with it. The row was still there, the
     * address was still on the record, and the Reviews list still showed the link for the
     * same review. All three arrays that make a row carry the pair now.
     */
    const page = await shown(Inbox)
    const ticketOn = (where: VueWrapper) =>
      lines(where)
        .find(line => line.row.text().includes('#412'))
        ?.out.map(link => link.attributes('href')) ?? []

    expect(ticketOn(page)).toContain('https://linear.app/acme/issue/ABC-231')

    await useReviewDesk().confirmBrief(17)
    await settle(page)

    /* The row is still here and is now about the draft. */
    const row = lines(page).find(line => line.row.text().includes('#412'))
    expect(row!.row.text()).toContain('Draft ready')
    expect(ticketOn(page)).toEqual([
      'https://github.com/acme/portal/pull/412',
      'https://linear.app/acme/issue/ABC-231',
    ])
  })

  it('puts a row’s links beside the row’s own link, never inside it', async () => {
    /*
     * **The whole criterion, and it holds by construction rather than by a handler.** An
     * `<a>` inside an `<a>` is not something a browser will draw — the parser closes the
     * first — and a click handler that stopped the event would be a thing that can be got
     * wrong and a thing a keyboard can get round. So the assertion is structural: no link
     * out is a descendant of the link to the review.
     */
    for (const page of [await shown(Inbox), await shown(Reviews)]) {
      const withLinks = lines(page).filter(line => line.out.length > 0)
      expect(withLinks.length).toBeGreaterThan(0)

      for (const line of withLinks) {
        for (const link of line.out) {
          expect(
            line.row.element.contains(link.element),
            'a link out is not inside the row',
          ).toBe(false)
        }
        /* And the row still goes to the review, which is what it is for. */
        expect(line.row.attributes('href') ?? line.row.attributes('to') ?? '')
          .toMatch(/\/reviews\/\d+$/)
      }
    }
  })

  it('carries the same two links on a Reviews list row', async () => {
    const page = await shown(Reviews)
    const first = lines(page).find(line => line.row.text().includes('#412'))
    expect(first, 'the list row for #412').toBeDefined()

    expect(first!.out.map(link => link.attributes('href'))).toEqual([
      'https://github.com/acme/portal/pull/412',
      'https://linear.app/acme/issue/ABC-231',
    ])
  })

  it('carries the two links on a row no developer act is waiting on', async () => {
    /*
     * **The gap this closed, and the test that did not catch it.** The pair was served only
     * on the three arrays a needs-you row is built from, so a review in *none* of them — a
     * session working on it, or an author who has not answered — drew a row with a link to
     * its pull request and none to its ticket, while the Reviews list linked both for the
     * same review.
     *
     * The first version of this test named review 16, "a session running on it" — and
     * review 16 has no `running` layer at all. It is in `drafts_to_approve`, so the test
     * measured a needs-you row that had carried the pair for several commits and would have
     * passed with both new bindings deleted. Reviews **18** and **19** are the ones with a
     * running layer, and 43 is the posted one; the fixtures gave all three a null address,
     * so there was nothing to draw either. Both halves are fixed here: 18 and 43 have
     * addresses, and the rows asserted are theirs.
     */
    const page = await shown(Inbox)

    /* Review 18 is `acme/portal#409`, step 5 running, in no needs-you array. */
    const agent = lines(page).find(line => line.row.text().includes('#409'))
    expect(agent, 'the With the agent row for #409').toBeDefined()
    expect(agent!.row.text()).toContain('Code review')
    expect(agent!.out.map(link => link.attributes('href'))).toEqual([
      'https://github.com/acme/portal/pull/409',
      'https://linear.app/acme/issue/ABC-244',
    ])

    /* Review 43 is `acme/portal#403`, posted and not yet answered. */
    const author = lines(page).find(line => line.row.text().includes('#403'))
    expect(author, 'the Waiting on the author row for #403').toBeDefined()
    expect(author!.out.map(link => link.attributes('href'))).toEqual([
      'https://github.com/acme/portal/pull/403',
      'https://linear.app/acme/issue/ABC-238',
    ])
  })

  it('names the ticket on those rows even when it cannot link it', async () => {
    /*
     * The other half of the same gap. The contract says of `ticket_url` that null is "a
     * review with an id and no address, which the row then names on its own line and does
     * not link" — which was true of the needs-you rows and the Reviews list, and false of
     * these two: their meta line was the repository alone. So serving them the pair closed
     * "cannot link its ticket" and left "cannot even name it" open, under text saying
     * otherwise.
     */
    const page = await shown(Inbox)

    /* Review 19 is `acme/billing-api#93`, step 3 running, ticket ABC-246 and no address. */
    const row = lines(page).find(line => line.row.text().includes('#93'))
    expect(row, 'the With the agent row for #93').toBeDefined()
    expect(row!.meta.text(), 'the id is named on the row').toContain('ABC-246')
    expect(
      row!.out.map(link => link.attributes('href')),
      'and the pull request is the only link',
    ).toEqual(['https://github.com/acme/billing-api/pull/93'])
  })

  it('names the ticket on a posted row that has no address either', async () => {
    /*
     * **The same half-gap on the other group, which nothing reached.** Proved by mutation:
     * reverting "Waiting on the author"'s meta to the repository alone left the whole suite
     * green, because no posted fixture had the id-without-address shape *and* was drawn in
     * that group — review 12 has it and is subtracted into "Needs you", and review 43 has
     * an address. The case is live in the real binary, where the end-to-end seed's posted
     * review carries `ABC-244` and no `--ticket-url`.
     *
     * The address is taken off review 43 for this test rather than out of the fixtures,
     * because the test above needs it there: the two assertions want the same row in its
     * two states.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map(detail =>
        detail.review.id === 43
          ? { ...detail, review: { ...detail.review, ticket_url: null } }
          : detail),
    })

    const page = await shown(Inbox)
    const row = lines(page).find(line => line.row.text().includes('#403'))
    expect(row, 'the Waiting on the author row for #403').toBeDefined()
    expect(row!.meta.text(), 'the id is named on the row').toContain('ABC-238')
    expect(
      row!.out.map(link => link.attributes('href')),
      'and the pull request is the only link',
    ).toEqual(['https://github.com/acme/portal/pull/403'])
  })

  it('draws no ticket link on a row whose review has an id and no address', async () => {
    const page = await shown(Reviews)
    /* Review 41 is `#514`, ticket ABC-402, and the record holds no address for it. */
    const row = lines(page).find(line => line.row.text().includes('#514'))
    expect(row, 'the list row for #514').toBeDefined()

    /* The pull request alone, and the ticket still named on the row's own meta line. */
    expect(row!.out).toHaveLength(1)
    expect(row!.out[0]!.attributes('href')).toBe('https://github.com/acme/portal/pull/514')
    expect(row!.meta.text()).toContain('ABC-402')
  })

  it('does not offer to open a pull request it cannot build a link to', async () => {
    /*
     * **A row whose only purpose is a link has to say when there is no link.** `prUrl`
     * refuses a `repo` that is not a repository name — a released Review Desk could store
     * `acme/portal#x`, and nothing can repair the column, because `repo` is identity — and
     * `QueueRow` then draws the row as a `div` rather than an anchor. The row went on saying
     * "Open on GitHub" in the accent colour with the "opens in a new tab" hint gone:
     * advertising an action it could not perform.
     */
    const source = loadSource()
    await resetDesk({
      own_prs: source.own_prs.map((item, at) =>
        at === 0
          ? { ...item, pull_request: { ...item.pull_request, repo: 'acme/portal#x' } }
          : item),
    })

    const page = await shown(Inbox)
    const row = lines(page).find(line => line.text().includes('acme/portal#x'))
    expect(row, 'the row for the unlinkable name').toBeDefined()
    expect(row!.row.element.tagName.toLowerCase(), 'it is not an anchor').toBe('div')
    expect(row!.row.text()).not.toContain('Open on GitHub')
    expect(row!.row.text()).toContain('not a repository name')

    /* And a row whose name is fine still offers it. */
    const fine = lines(page).find(line => line.row.text().includes('Open on GitHub'))
    expect(fine, 'the other own-pull-request rows are unaffected').toBeDefined()
    expect(fine!.row.attributes('href')).toMatch(/^https:\/\/github\.com\//)
  })

  it('keeps the figures the boards do not draw, rather than dropping them', async () => {
    const page = await shown(Inbox)
    /* `handled_without_you` and a waiting rule proposal both reach the screen. */
    expect(page.text()).toContain('Handled without you this week')
    expect(page.text()).toContain('9 description problems caught by the CI check')
    expect(page.text()).toContain('11 nits filed as 3 tickets')
    expect(page.text()).toContain('1 rule proposal waiting on you')
  })

  it('reads as new, not as broken, on a database with nothing in it', async () => {
    await resetDesk({
      reviews: [],
      drafts: [],
      rules: [],
      repos: [],
      own_prs: [],
      /*
       * **A fourth thing an empty database has to be empty of.** DEV-996 put a record in
       * the source that is not a review, so emptying the reviews no longer empties the
       * queue: a recorded review request draws a row with no review behind it, which is
       * exactly what it is for. A database with nothing in it has no requests either.
       */
      review_requests: [],
      session_liveness: {},
    })
    const page = await shown(Inbox)
    const text = page.text()

    expect(text).toContain('Nothing here yet')
    /*
     * **"Nothing is on the desk"**, which the inbox can say, and it was "This database holds
     * no reviews", which it cannot: a dismissed review is in no inbox array (self-review of
     * DEV-1325, round 1, F2). The card links *Every review* for the ones that left.
     */
    expect(text).toContain('Nothing is on the desk')
    /* And it says the one thing that fills it, with the field to do it from. */
    expect(text).toContain('review-desk')
    expect(page.find('input#start-empty').exists()).toBe(true)
    /* Not an error, and not a count of nought reviews. */
    expect(page.find('.notice--blocked').exists()).toBe(false)
    expect(text).not.toContain('0 reviews need you')
  })
})

/*
 * **The queue's single row for a pull request whose later round has posted. DEV-983.**
 *
 * Patrick's queue on 14 October 2026 drew `globex/portal#2372`'s two rounds as one row
 * saying "round 1" and opening round 1, though round 2 had been posted the day before. Two
 * faults met on that row: an earlier round's code change that a posted round had already
 * read was still counted as waiting, and the two arrays that know a pull request's newest
 * round could join onto a row without renumbering it.
 *
 * Its own describe rather than cases inside "the queue", because every test there asserts
 * over the seeded desk as it stands — the heading's count, the repository chips — and these
 * each need round 2 posted, which changes both.
 */
describe('a pull request whose later round has posted', () => {
  const ROUND_ONE = 62
  const ROUND_TWO = 63
  const ROUND_ONE_HEAD = 'c3d4e53'
  const ROUND_TWO_HEAD = 'd4e5f64'
  /** A commit after round 2's head, which no round of the fixture records. */
  const LATER_HEAD = 'e5f6a75'

  /** The detail the harvester writes for a code change, at this commit and comparison. */
  const changeDetail = (commit: string, from: string, to: string) => JSON.stringify({
    file: 'app/Providers/CounterServiceProvider.php',
    line: 72,
    lines_changed: false,
    file_status: 'modified',
    commit,
    basis: `compare ${from}...${to}`,
  })

  const codeChanged = (review: number, id: number, detail: string) => ({
    id,
    review_id: review,
    finding_seq: 1,
    finding_key: 'F1' as const,
    kind: 'code_changed_after' as const,
    actor: 'harvester' as const,
    occurred_at: '2026-10-13T06:00:00Z',
    detail,
  })

  /**
   * The same outcome, recorded after round 2 opened.
   *
   * **The fixture's reply is at `2026-10-12T08:15:00Z` and round 2 opened at
   * `2026-10-12T16:10:00Z`**, so as the fixture stands DEV-990 reads round 2's session as
   * having answered it — it was there to read when that round opened. These rows are about
   * how a *live* reply is drawn on the newest round's row, which needs a reply the next
   * round was never open to read, so the kept outcomes are moved past that opening. Round 1
   * holds one, and it is that reply.
   */
  const afterRoundTwoOpened = <T extends { occurred_at: string }>(outcome: T): T => ({
    ...outcome,
    occurred_at: '2026-10-12T18:00:00Z',
  })

  /**
   * The desk with round 2 posted, and these outcomes on each round.
   *
   * Posting round 2's draft is also what takes it out of "drafts to approve", which is the
   * state the issue's fixtures are in: both rounds reviewed and posted, nothing drafted.
   */
  async function twoRounds(options: {
    onRoundOne?: ReturnType<typeof codeChanged>[]
    onRoundTwo?: ReturnType<typeof codeChanged>[]
    keepRoundOneReply?: boolean
  }) {
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map((detail) => {
        if (detail.review.id === ROUND_ONE) {
          return {
            ...detail,
            outcomes: [
              ...(options.keepRoundOneReply ? detail.outcomes.map(afterRoundTwoOpened) : []),
              ...(options.onRoundOne ?? []),
            ],
          }
        }
        if (detail.review.id === ROUND_TWO) {
          return {
            ...detail,
            review: { ...detail.review, github_review_id: 'PRR_globex2372r2' },
            outcomes: options.onRoundTwo ?? [],
          }
        }
        return detail
      }) as typeof source.reviews,
      drafts: source.drafts.map(detail =>
        detail.draft.review_id === ROUND_TWO
          ? {
              ...detail,
              draft: {
                ...detail.draft,
                status: 'posted' as const,
                event: 'comment' as const,
                posted_at: '2026-10-13T05:00:00Z',
              },
            }
          : detail) as typeof source.drafts,
    })
  }

  /** The rows under a heading, whatever that group draws them from. */
  function rowsUnder(page: VueWrapper, heading: string) {
    const group = page.findAll('section').find(one => one.text().startsWith(heading))
    return group ? group.findAll('.queue-line') : []
  }

  /** The rows of `globex/portal` the page draws anywhere, for the chip's count. */
  function globexRows(page: VueWrapper) {
    return [
      ...rowsUnder(page, 'Waiting on you'),
      ...rowsUnder(page, 'With the agent'),
      ...rowsUnder(page, 'Waiting on the author'),
    ].filter(row => row.text().includes('globex/portal'))
  }

  it('draws no "code changed" row for a change the posted round read', async () => {
    await twoRounds({
      onRoundOne: [codeChanged(
        ROUND_ONE,
        9200,
        changeDetail(ROUND_TWO_HEAD, ROUND_ONE_HEAD, ROUND_TWO_HEAD),
      )],
    })
    const page = await shown(Inbox)

    const needing = rowsUnder(page, 'Waiting on you').filter(row => row.text().includes('#2372'))
    expect(needing, 'nothing about #2372 is waiting on the developer').toHaveLength(0)

    const posted = rowsUnder(page, 'Waiting on the author')
      .filter(row => row.text().includes('#2372'))
    expect(posted, 'one row, under the group that says who has it').toHaveLength(1)
    expect(posted[0]!.text()).toContain('Round 2 of 2 posted')
    expect(posted[0]!.text()).not.toContain('changed')
    expect(posted[0]!.find('.row').attributes('href')).toBe(`/reviews/${ROUND_TWO}`)
  })

  it('draws a change after that head as the newest round’s', async () => {
    await twoRounds({
      onRoundOne: [codeChanged(
        ROUND_ONE,
        9200,
        changeDetail(LATER_HEAD, ROUND_ONE_HEAD, LATER_HEAD),
      )],
      onRoundTwo: [codeChanged(
        ROUND_TWO,
        9201,
        changeDetail(LATER_HEAD, ROUND_TWO_HEAD, LATER_HEAD),
      )],
    })
    const page = await shown(Inbox)

    const rows = rowsUnder(page, 'Waiting on you').filter(row => row.text().includes('#2372'))
    expect(rows, 'one row for one pull request').toHaveLength(1)
    expect(rows[0]!.text()).toContain('round 2')
    expect(rows[0]!.text()).toContain('The code under F1 changed')
    expect(rows[0]!.text(), 'the change is this round’s, so no earlier round is named')
      .not.toContain('round 1')
    expect(rows[0]!.find('.row').attributes('href')).toBe(`/reviews/${ROUND_TWO}`)
  })

  it('draws an earlier round’s reply on the newest round’s row, saying which', async () => {
    await twoRounds({
      keepRoundOneReply: true,
      onRoundOne: [codeChanged(
        ROUND_ONE,
        9200,
        changeDetail(ROUND_TWO_HEAD, ROUND_ONE_HEAD, ROUND_TWO_HEAD),
      )],
    })
    const page = await shown(Inbox)

    const rows = rowsUnder(page, 'Waiting on you').filter(row => row.text().includes('#2372'))
    expect(rows, 'one row for one pull request').toHaveLength(1)
    const row = rows[0]!
    /*
     * **The row is round 2: its number and its link.** The reply is on round 1 and is still
     * drawn, with the round it was left on — DEV-957's wording for exactly this, now
     * reachable on a row whose next action *is* the reply.
     */
    expect(row.text()).toContain('round 2')
    expect(row.find('.row').attributes('href')).toBe(`/reviews/${ROUND_TWO}`)
    expect(row.text()).toContain('The author replied to F1')
    expect(row.text()).toContain('replied to round 1')
    /* And the ticket, which is read from the item about the round the row is. */
    expect(row.text()).toContain('DEV-958')
  })

  it('numbers the row for a newest round nothing else in the answer mentions', async () => {
    /*
     * **Round 2 opened and nothing written to it**, which is what a dispatcher does the
     * moment GitHub shows a new head after a post. It is then in no array of its own — not
     * the newest posted round, no draft at a status, no unconfirmed brief and no running
     * step — so the row is in the answer only through round 1's reply, and the item's
     * `rounds_on_pr` is the only thing that can say which round the row is. Before that
     * field the row said "round 1" and the click went to round 1. Found by a review of this
     * branch.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map((detail) => {
        if (detail.review.id !== ROUND_TWO) return detail
        return {
          ...detail,
          review: { ...detail.review, github_review_id: null },
          outcomes: [],
          /* Nothing running, so `in_progress` does not mention it either. */
          layers: detail.layers.map(layer =>
            layer.state === 'running' ? { ...layer, state: 'pending' as const } : layer),
        }
      }) as typeof source.reviews,
      drafts: source.drafts.map(detail =>
        detail.draft.review_id === ROUND_TWO
          ? { ...detail, draft: { ...detail.draft, status: 'drafting' as const } }
          : detail) as typeof source.drafts,
    })

    /* Renamed after round 1, so the title has a round to be chosen by. */
    for (const detail of currentSource().reviews) {
      if (detail.review.id === ROUND_ONE) detail.review.title = 'The old name'
      if (detail.review.id === ROUND_TWO) detail.review.title = 'The name it has now'
    }

    const page = await shown(Inbox)
    const rows = rowsUnder(page, 'Waiting on you').filter(row => row.text().includes('#2372'))
    expect(rows, 'one row for one pull request').toHaveLength(1)
    expect(rows[0]!.text()).toContain('round 2')
    expect(rows[0]!.text()).toContain('replied to round 1')
    expect(rows[0]!.find('.row').attributes('href')).toBe(`/reviews/${ROUND_TWO}`)
    /*
     * **And the ticket, which the first fix lost here.** No item above the reply is about
     * round 2, and a row takes a ticket only from something about the round it is numbered
     * for — DEV-957 — so the row had a ticket on the record and nothing to reach it with.
     * Found by a review of the first fix batch.
     */
    expect(rows[0]!.text()).toContain('DEV-958')
    /*
     * **And round 2's own title.** A pull request renamed between rounds is the case the
     * title is chosen by round for, and here no item above the reply is about round 2 — so
     * the title comes off `newest_round` like the ticket beside it. Found by a review of
     * the third fix batch.
     */
    expect(rows[0]!.text()).toContain('The name it has now')
    expect(rows[0]!.text()).not.toContain('The old name')
  })

  it('titles and marks a raised row for the round it is, not the round that raised it',
    async () => {
      /*
       * **A pull request renamed between rounds, with the row raised past the item that
       * made it.** The title was taken from whichever item did the raising, and a reply
       * item raising a row to the newest round is an item about the *older* one — so the
       * row drew round 1's title under round 2's number, and the equal-round posted item
       * could not correct it because `raise` returns early. And `is_delta` came from the
       * one array that carries it, so a row with no draft said nothing about being a
       * review of changes since the last one. Both found by a review of the second fix
       * batch.
       */
      await twoRounds({
        keepRoundOneReply: true,
        onRoundOne: [codeChanged(
          ROUND_ONE,
          9200,
          changeDetail(ROUND_TWO_HEAD, ROUND_ONE_HEAD, ROUND_TWO_HEAD),
        )],
      })
      /*
       * Renamed after round 1, which is a thing authors do. Written onto the live desk
       * rather than passed to `resetDesk`, because `twoRounds` has already built the
       * overrides this case needs and a second reset would undo them.
       */
      for (const detail of currentSource().reviews) {
        if (detail.review.id === ROUND_ONE) detail.review.title = 'The old name'
        if (detail.review.id === ROUND_TWO) detail.review.title = 'The name it has now'
      }

      const page = await shown(Inbox)
      const rows = rowsUnder(page, 'Waiting on you').filter(row => row.text().includes('#2372'))
      expect(rows, 'one row for one pull request').toHaveLength(1)
      expect(rows[0]!.text()).toContain('The name it has now')
      expect(rows[0]!.text(), 'and not the name the round that made the row carries')
        .not.toContain('The old name')
      expect(rows[0]!.text(), 'round 2 is a review of changes since round 1')
        .toContain('changes since your last review')
    })

  it('draws no measurement from another round beside an earlier round’s reply', async () => {
    /*
     * **The guard this change removed was the thing keeping these apart.** A posted item
     * could not attach to a row of another round, and its own comment named the failure:
     * "round 1's reply beside round 2's counts". Renumbering the row to the newest round
     * makes that guard pass, so the two met on one line — "The author replied to F1 · Not
     * harvested yet", a reply beside a measurement saying nothing has come back. Found by
     * a review of the fourth fix batch.
     */
    await twoRounds({
      keepRoundOneReply: true,
      onRoundOne: [codeChanged(
        ROUND_ONE,
        9200,
        changeDetail(ROUND_TWO_HEAD, ROUND_ONE_HEAD, ROUND_TWO_HEAD),
      )],
    })
    const page = await shown(Inbox)

    const rows = rowsUnder(page, 'Waiting on you').filter(row => row.text().includes('#2372'))
    expect(rows, 'one row for one pull request').toHaveLength(1)
    expect(rows[0]!.text()).toContain('The author replied to F1')
    expect(rows[0]!.text()).toContain('replied to round 1')
    expect(
      rows[0]!.text(),
      'and no figure about the round the reply is not on',
    ).not.toContain('Not harvested yet')
  })

  it('says a round has no title rather than keeping an earlier round’s', async () => {
    /*
     * **A round recorded with no title.** The title is chosen by round, and skipping a null
     * made that true except where the round the row is has none — which is the one case the
     * contract says the row must say it has none. Found by a review of the fourth fix batch.
     */
    await twoRounds({
      keepRoundOneReply: true,
      onRoundOne: [codeChanged(
        ROUND_ONE,
        9200,
        changeDetail(ROUND_TWO_HEAD, ROUND_ONE_HEAD, ROUND_TWO_HEAD),
      )],
    })
    for (const detail of currentSource().reviews) {
      if (detail.review.id === ROUND_ONE) detail.review.title = 'The old name'
      if (detail.review.id === ROUND_TWO) detail.review.title = null
    }

    const page = await shown(Inbox)
    const rows = rowsUnder(page, 'Waiting on you').filter(row => row.text().includes('#2372'))
    expect(rows, 'one row for one pull request').toHaveLength(1)
    expect(rows[0]!.text()).toContain('no title recorded')
    expect(rows[0]!.text()).not.toContain('The old name')
  })

  it('numbers a "With the agent" row for the newest round, not the session’s', async () => {
    /*
     * **The one group the needs-you merge does not touch.** "With the agent" draws its rows
     * from `in_progress` directly, and `reviews_in_progress` has no newest-round
     * restriction — so a session running on round 1 while round 2 has been opened and not
     * yet written to drew a row numbered for and linked to round 1. DEV-983's second fault,
     * one group over. Found by a review of the fourth fix batch.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map((detail) => {
        /* Round 1: a session back at its code review, and nothing waiting on anybody. */
        if (detail.review.id === ROUND_ONE) {
          return {
            ...detail,
            review: { ...detail.review, title: 'The old name' },
            outcomes: [],
            layers: detail.layers.map(layer =>
              layer.number === 5
                ? { ...layer, state: 'running' as const }
                : layer.state === 'running' ? { ...layer, state: 'pending' as const } : layer),
          }
        }
        /* Round 2: opened, and nothing written to it. */
        if (detail.review.id === ROUND_TWO) {
          return {
            ...detail,
            review: {
              ...detail.review,
              github_review_id: null,
              title: 'The name it has now',
            },
            outcomes: [],
            layers: detail.layers.map(layer =>
              layer.state === 'running' ? { ...layer, state: 'pending' as const } : layer),
          }
        }
        return detail
      }) as typeof source.reviews,
      drafts: source.drafts.map(detail =>
        detail.draft.review_id === ROUND_TWO
          ? { ...detail, draft: { ...detail.draft, status: 'drafting' as const } }
          : detail) as typeof source.drafts,
    })

    const page = await shown(Inbox)
    expect(
      rowsUnder(page, 'Waiting on you').filter(row => row.text().includes('#2372')),
      'nothing about #2372 is waiting on the developer',
    ).toHaveLength(0)

    const rows = rowsUnder(page, 'With the agent').filter(row => row.text().includes('#2372'))
    expect(rows, 'one row, under the group that says who has it').toHaveLength(1)
    const row = rows[0]!
    expect(row.text()).toContain('round 2')
    expect(row.text()).toContain('The name it has now')
    expect(row.find('.row').attributes('href')).toBe(`/reviews/${ROUND_TWO}`)
    /*
     * And which round the *session* is on, because the step the row draws is that round's
     * and a reader should not have to guess — the same sentence `alsoWaiting` says about a
     * reply on an earlier round.
     */
    expect(row.text()).toContain('a session is on round 1')
  })

  it('counts the row it draws, in the heading and in the repository chip', async () => {
    await twoRounds({
      keepRoundOneReply: true,
      onRoundOne: [codeChanged(
        ROUND_ONE,
        9200,
        changeDetail(ROUND_TWO_HEAD, ROUND_ONE_HEAD, ROUND_TWO_HEAD),
      )],
    })
    const page = await shown(Inbox)

    const drawn = rowsUnder(page, 'Waiting on you')
    expect(tabCount(page, 'Waiting on you')).toBe(drawn.length)
    /*
     * **And the chip counts the rows pressing it shows**, which is the rule `repoTabs`
     * states. A row that had failed to merge would show here as a number one too high.
     */
    const chip = page.findAll('button, label, span')
      .map(one => one.text())
      .find(text => text.startsWith('globex/portal'))
    expect(chip, 'the repository has a chip').toBeDefined()
    expect(chip).toContain(String(globexRows(page).length))
  })
})

/*
 * **`/reviews/{id}` is a redirect, and the tests that were here went with the page.**
 *
 * It drew the whole of a review as paragraphs — the problem, the options, every finding and
 * its reasoning — and DEV-885 and DEV-878 replaced it with a page per step. What it asserted
 * is asserted on the pages that draw those things now:
 *
 * | What was tested here | Where it is now |
 * |---|---|
 * | the seven layers, the problem, its diagram, the option that was built | `step-pages.nuxt.spec.ts` |
 * | recorded text keeping its paragraphs and its measure | `step-pages.nuxt.spec.ts`, and `code-review.nuxt.spec.ts` for a finding's evidence |
 * | every finding with its severity and disposition, and what was not checked | `code-review.nuxt.spec.ts` |
 * | the brief confirmation's three states | `step-pages.nuxt.spec.ts` |
 * | the author's replies on a posted review | `code-review.nuxt.spec.ts`, on the finding each is about |
 * | "not on the desk" for a review that is not there | `step-pages.nuxt.spec.ts` |
 *
 * **One is not carried over, and it is the disposition panel.** The old page moved a finding
 * between the draft and held back through `setFindingDisposition`, with a free-text reason.
 * The code review page decides through `decideFinding` instead — eight decisions, each
 * leaving an outcome that says the developer made it — so the panel has no equivalent to
 * port. `setFindingDisposition` is still the contract's operation for an agent and is still
 * covered in `desk.spec.ts`; nothing in the dashboard calls it any more.
 */
describe('the review’s own address, which is Overview', () => {
  beforeEach(async () => {
    await resetDesk()
  })

  /*
   * **`/reviews/{id}` is Overview** (DEV-1326): the bottom line, where it stands, and the
   * five questions — or, once replies are in, *Since you posted* and *What came back*. Each
   * of the three is chosen from the record alone; `test/overview.spec.ts` holds the rules,
   * and these assert that the page draws what they answer, one review per state.
   */
  it('draws the header with Overview marked, and the case one link away', async () => {
    const page = await shown(OneReview, { route: '/reviews/17' })
    expect(page.find('[data-testid="review-header"]').exists()).toBe(true)
    expect(page.find('.tabs [aria-current="page"]').text()).toBe('Overview')
    const links = page.find('[data-testid="questions"]').findAll('a').map(one => one.attributes('href'))
    expect(links).toContain('/reviews/17/understanding')
    expect(links).toContain('/reviews/17/understanding#what-was-chosen')
  })

  it('keeps the seven-step trail, folded under Where it stands', async () => {
    const page = await shown(OneReview, { route: '/reviews/17' })
    const fold = page.find('[data-testid="seven-steps"]')
    expect(fold.element.tagName).toBe('DETAILS')
    expect(fold.find('.trail').exists(), 'the trail moved, it did not vanish').toBe(true)
  })

  it('ready: the brief\'s headline, its facts, the five stages and five questions', async () => {
    const page = await shown(OneReview, { route: '/reviews/41' })
    const bottom = page.find('[data-testid="bottom-line"]')
    expect(bottom.attributes('data-state')).toBe('ready')
    expect(bottom.text()).toContain('The bottom line')
    expect(bottom.text()).not.toContain('Not written yet')
    expect(page.findAll('[data-testid="where-it-stands"] li').map(one => one.text()))
      .toEqual(['Brief ready', 'Code review', 'Draft ready', 'Posted', 'Replies in'])
    expect(page.find('[data-testid="where-it-stands"] [aria-current="step"]').text()).toBe('Draft ready')
    expect(page.findAll('[data-testid="questions"] .row')).toHaveLength(5)
    expect(page.find('[data-testid="came-back"]').exists()).toBe(false)
    const eye = page.find('[data-testid="needs-your-eye"]')
    expect(eye.text()).toContain('Needs your eye')
    expect(eye.findAll('.card').length).toBeGreaterThan(0)
    expect(eye.findAll('.card').length).toBeLessThanOrEqual(3)
    expect(eye.findAll('.tag').length, 'graded findings carry their severity').toBe(eye.findAll('.card').length)
  })

  it('being written: says the bottom line is not written, marks what is writing, and draws no action', async () => {
    const page = await shown(OneReview, { route: '/reviews/19' })
    const bottom = page.find('[data-testid="bottom-line"]')
    expect(bottom.attributes('data-state')).toBe('being_written')
    expect(bottom.text()).toContain('Not written yet.')
    expect(page.find('[data-testid="where-it-stands"] [aria-current="step"]').text()).toBe('Brief · writing')
    expect(page.findAll('[data-testid="questions"] .row[data-mark="writing"]').length).toBeGreaterThan(0)
    expect(page.find('[data-testid="primary-action"]').exists()).toBe(false)
  })

  it('replies in: Since you posted, What came back with a basis on every row, and no questions', async () => {
    const page = await shown(OneReview, { route: '/reviews/12' })
    const bottom = page.find('[data-testid="bottom-line"]')
    expect(bottom.attributes('data-state')).toBe('replies_in')
    expect(bottom.text()).toContain('Since you posted')
    expect(page.find('[data-testid="questions"]').exists()).toBe(false)
    const rows = page.findAll('[data-testid="came-back"] .row')
    expect(rows.length).toBeGreaterThan(0)
    for (const row of rows) {
      expect(row.find('[data-testid="basis"]').text()).toMatch(/^(ran|read|told|not re-checked)$/)
    }
    expect(page.find('[data-testid="came-back"]').text(), 'nothing claims a re-run').not.toMatch(/\bran\b/)
    expect(page.find('[data-testid="where-it-stands"] [aria-current="step"]').text()).toBe('Replies in')
  })
})

describe('the draft preview', () => {
  beforeEach(async () => {
    await resetDesk()
  })

  async function open(id: number) {
    return shown(DraftPreview, { route: `/reviews/${id}/draft` })
  }

  /** The header's action, which on Draft is the sign-off itself (DEV-1329). */
  function signOff(page: VueWrapper) {
    return page.find('button[data-testid="primary-action"]')
  }

  /** One of the preview's views, by its label. */
  function viewTab(page: VueWrapper, label: string) {
    const tab = page.findAll('[role="tab"]').find(one => one.text() === label)
    if (!tab) throw new Error(`there is no view labelled ${label}`)
    return tab
  }

  it('says that nothing has been posted', async () => {
    const page = await open(17)
    expect(page.text()).toContain('Nothing has been posted. This is what GitHub will show.')
  })

  it('renders the body, keeping the folded section folded', async () => {
    const page = await open(17)
    expect(page.text()).toContain('The queue-with-backoff approach fits the ticket')
    /*
     * The body's own fold, not the first on the page: since DEV-1141 the conversation with
     * the session is a fold too, under the strip and above the body.
     */
    const fold = page.findAll('details').find(one => !one.attributes('data-testid'))!
    expect(fold.exists()).toBe(true)
    expect(fold.attributes('open')).toBeUndefined()
    expect(fold.find('summary').text()).toContain('Proof')
  })

  it('hands the body’s mermaid fence to a diagram rather than a code block', async () => {
    const page = await open(17)
    expect(page.find('figure').exists()).toBe(true)
    expect(page.html()).not.toContain('class="language-mermaid"')
  })

  /*
   * S05's three views — Rendered, Markdown, *Changes since you read it* — and the editor the
   * page already had, which no picture draws and which stays because nothing is removed.
   */
  it('offers the views as tabs, the editor among them', async () => {
    const page = await open(17)
    const tabs = page.findAll('[role="tab"]')
    expect(tabs.map(tab => tab.text())).toEqual(['Rendered', 'Markdown', 'Changes since you read it', 'Edit'])
    expect(tabs[0]!.attributes('aria-selected')).toBe('true')

    await tabs[1]!.trigger('click')
    expect(page.find('pre').text()).toContain('```mermaid')

    await viewTab(page, 'Changes since you read it').trigger('click')
    expect(page.find('.changes').text()).toContain('The head has not moved since this round read it at')

    await viewTab(page, 'Edit').trigger('click')
    expect(page.find('textarea#draft-body').exists()).toBe(true)
  })

  it('shows the checks, counted from the body as it stands', async () => {
    const page = await open(17)
    const text = page.text()
    expect(text).toContain('Visible words')
    expect(text).toContain('of 150')
    expect(text).toContain('Findings in the body')
    expect(text).toContain('3 of 3')
    expect(text).toContain('Review lint')
    expect(text).toContain('Passes')
  })

  /*
   * **The one way out of a sign-off, offered where the sign-off was made.** A draft the
   * hand-over refuses — one approved before the composition changed shape — could not be
   * posted, rewritten or sent back, which the session building the posting half measured.
   * The page offers taking the sign-off back, and says why on a draft that is stuck.
   */
  it('offers taking the sign-off back on an approved draft, and says why on a stale one', async () => {
    expect((await useReviewDesk().approveDraft(41, 'request_changes')).ok).toBe(true)

    const page = await open(41)
    const back = page.findAll('button').find(one =>
      one.text() === 'Take back the sign-off and send it back')
    expect(back, 'the button is offered on an approved draft').toBeDefined()
    expect(back!.attributes('disabled')).toBeUndefined()
    expect(page.text()).toContain('Signed off. Will be posted as')

    /* And the sign-off goes with it: the record holds no event once it is taken back. */
    expect((await useReviewDesk().sendBackDraft(41, 'the index is in the old shape')).ok)
      .toBe(true)
    const after = await open(41)
    expect(after.text()).toContain('Sent back.')
    expect(after.text()).toContain('the index is in the old shape')
  })

  /*
   * **The preview is one document, and every finding in it is drawn once.** DEV-929 made the
   * body an index: a finding with a line inside the diff became a row in it and a comment on
   * the code. The page then drew that finding twice — once in the table and once as a thread
   * — and drew an unanchored one twice as well, in the table and as its own section.
   *
   * The index is the duplicate, so the rendered tab folds it to one line; the threads move
   * inside the same card under the body; and each half carries a label saying where it
   * posts.
   *
   * **Folded, and not taken out.** The first version of this left the index out of the
   * rendered tab and named the tab that still had it. Patrick ruled against that on 16
   * October 2026 — "we shouldn't be signing off on something that isn't what we're posting"
   * — so the whole table is still in this preview, one click from open.
   *
   * Review 41 is the real-length example: twelve posted findings, nine of them anchored.
   */
  it('draws each finding once, and says where each half of the page posts', async () => {
    const page = await open(41)
    const body = page.find('.preview').text()

    /*
     * The two labels: this is the body, and those are the comments. The comments are S05's
     * table under the preview's card now (DEV-1329), in the same column.
     */
    expect(body).toContain('Posts as the review body')
    expect(page.find('.main').text()).toContain('Posts as 9 comments on the code')

    /* The index is folded, with its size on the one line the fold shows. */
    expect(body).toContain('Index · 12 findings')
    expect(body).not.toContain('is left out of this preview')

    /* And folded means it is still here: a fold, with the index's own heading inside it. */
    const fold = page.find('.rendered details')
    expect(fold.exists()).toBe(true)
    expect(fold.find('summary').text()).toContain('Index · 12 findings')
    expect(fold.text()).toContain('Open — needs a decision')
    expect(fold.find('table').exists()).toBe(true)

    /* F9 is anchored, so it is drawn as a thread and nowhere else. */
    expect(body).not.toContain('Blocker · F9 · The column policy')

    const threads = page.find('.threads')
    expect(threads.findAll('.thread')).toHaveLength(9)
    expect(threads.text()).toContain('app/Reporting/ColumnPolicy.php:52')
    /* And the comment as the author will read it, with the severity before a word of it. */
    expect(threads.text()).toContain('Blocker · F9')
  })

  /**
   * **The outline is the index, as navigation** — step 1.3 of the design loop.
   *
   * Three panes: what posts in the order it posts, the preview, and what you do about it.
   * The outline carries more than the index did, because the body's prose blocks are places
   * a reader wants to get back to and the index never listed them; and it is built from the
   * body and the threads rather than from the index's own table, so a draft written before
   * the house style grew one still has an outline.
   *
   * **It is not a second copy of the index.** The index is one folded line inside the body,
   * where it posts from. This is a way around the document.
   */
  it('draws an outline of what posts, in the order it posts', async () => {
    const page = await open(41)
    const rows = page.findAll('.outline-row')

    expect(rows.length).toBeGreaterThan(3)
    /* The body first, then the comments on the code — the order GitHub receives them in. */
    const lands = rows.map(row => row.find('.outline-lands').exists()
      ? row.find('.outline-lands').text()
      : null)
    expect(lands.filter(one => one === 'on the code')).toHaveLength(9)
    expect(lands.lastIndexOf('in the body')).toBeLessThan(lands.indexOf('on the code'))

    /* And the opening prose is in it, which the index never carried. */
    expect(page.find('.outline').text()).toContain('Problem fit')
  })

  /*
   * An outline whose rows go nowhere is a table of contents for a document with no page
   * numbers. jsdom computes no layout and implements no scrolling, so what is asserted is
   * the half it can hold: every row names an anchor the preview actually draws.
   */
  it('gives every outline row a part of the preview to reach', async () => {
    const page = await open(41)

    for (const row of page.findAll('.outline-row')) {
      const go = row.find('button')
      await go.trigger('click')
      await nextTick()
      expect(page.find('.outline-go--reached').exists()).toBe(true)
    }

    /* The body is drawn in pieces, each with its own anchor. */
    expect(page.findAll('.block').length).toBeGreaterThan(3)
    expect(page.find('#body-1').exists(), 'the opening prose').toBe(true)
    expect(page.find('#thread-F9').exists(), 'and the blocker’s comment').toBe(true)
  })

  /*
   * **The anchors belong to the rendered tab.** A row pressed while the Markdown tab or the
   * editor is showing would otherwise scroll to nothing, which reads as a broken control
   * rather than as a tab being in the way.
   */
  it('comes back to the rendered tab before going to a part of the post', async () => {
    const page = await open(41)
    const markdown = page.findAll('[role="tab"]').find(tab => tab.text() === 'Markdown')!
    await markdown.trigger('click')
    await nextTick()
    expect(page.find('.source').exists()).toBe(true)

    await page.find('.outline-go').trigger('click')
    await nextTick()

    expect(page.find('.source').exists()).toBe(false)
    expect(page.find('.rendered').exists()).toBe(true)
  })

  /*
   * **The pieces are the body.** The rendered tab cuts it at its own headings so that each
   * part can be reached, and the one thing that must stay true of the pieces is that they
   * are what posts — the same rule the index's fold is held to.
   */
  it('draws every part of the body across the blocks', async () => {
    const page = await open(41)
    const drawn = page.find('.blocks').text()

    expect(drawn).toContain('Problem fit')
    expect(drawn).toContain('Index · 12 findings')
    expect(drawn).toContain('Should · F14')
  })

  /*
   * **The fold is the preview's, and the record's body is untouched.** The rendered tab
   * wraps the index in a `<details>`; the characters that post carry no such thing, and the
   * tab beside the preview shows them as they are.
   */
  it('keeps the index in the markdown the session hands over', async () => {
    const page = await open(41)
    const markdown = page.findAll('[role="tab"]').find(tab => tab.text() === 'Markdown')!
    await markdown.trigger('click')
    await nextTick()

    const source = page.find('.source').text()
    expect(source).toContain('Open — needs a decision')
    expect(source).toContain('🔴 Blocker · F9')
    /*
     * And nothing of the preview's own fold. Not "no `<details>` at all": the house style's
     * own "How this review was made" is a fold the session wrote, and this body carries one
     * — which is the distinction worth asserting, since the preview must add its fold
     * without touching the ones that post.
     */
    expect(source).not.toContain('<summary>Index ·')
    expect(source).toContain('<details><summary>How this review was made')
  })

  /*
   * **And a draft with nothing to anchor says so.** Review 17's is written as one block of
   * markdown — the state the per-finding decisions refuse against, seeded deliberately — so
   * it has no block about any finding, nothing to index and nothing to hang a comment on.
   * That is a state rather than an absence, and the card says which it is rather than being
   * left empty.
   */
  /*
   * **The act is the first thing in the aside, and the notice it reports with goes with it.**
   *
   * The design pass measured the page it replaced: the rail ran out about 1,590px down a
   * 4,305px draft and did not move, so the one control this screen exists for was out of
   * reach for three quarters of the scroll and the right third of the screen was empty.
   *
   * **Asserted as order and containment, not as `position: sticky`.** jsdom computes no
   * layout, so a test that read the property would pass over a panel stuck to nothing —
   * what makes the sticking work is the aside stretching to the row, which is a stylesheet
   * fact this cannot see either. What it can hold is the part that was wrong: the sign-off
   * was built last and drawn last. `.pinned` first, with the act inside it.
   */
  /*
   * **DEV-1329 moved the act out of the aside and into the header**, and the header is
   * pinned on this tab so the act stays in reach for the whole scroll — the reach the old
   * aside's `.pinned` panel gave, measured by the design pass at a quarter of a 4,305px page
   * without it. jsdom computes no layout, so what is held is the part a template decides:
   * the header carries the pinned class here, there is no second sign-off, and the side
   * column opens on the verdict, above the checks. The sticking is `e2e`'s to measure.
   */
  it('makes the sign-off the header’s action, with Post as first in the side column', async () => {
    const page = await open(41)
    const aside = page.find('.aside')

    expect(signOff(page).exists()).toBe(true)
    expect(signOff(page).text()).toContain('Sign off and post')
    /* DEV-2072: what the press allows is said where it is pressed, and described to a reader. */
    const under = page.find('.action-under')
    expect(under.text()).toBe('An agent may post it as soon as you sign off.')
    expect(signOff(page).attributes('aria-describedby')).toBe(under.attributes('id'))
    expect(page.find('[data-testid="review-header"]').classes()).toContain('review-header--pinned')
    expect(page.findAll('button').filter(one => one.text().startsWith('Sign off'))).toHaveLength(1)
    expect(aside.findAll('button').some(one => one.text().startsWith('Sign off'))).toBe(false)

    const labels = aside.findAll('.rd-rubric').map(one => one.text())
    expect(labels[0]).toBe('Post as')
    expect(labels.indexOf('Post as')).toBeLessThan(labels.indexOf('Checks'))
  })

  it('says when no finding has a line inside the diff', async () => {
    const page = await open(17)
    const threads = page.find('.threads')

    expect(threads.find('.rd-label').text()).toBe('Nothing in this review posts on the code')
    expect(threads.find('.rd-empty').text())
      .toContain('has a line inside the diff to hang a comment on')
    /* One prose block, so the body is what the session wrote and carries no index. */
    expect(page.find('.preview').text()).not.toContain('Open — needs a decision')
  })

  /*
   * **One line a finding, and the verb once.** DEV-928: the panel printed every toggle as
   * its own line and the verb twice — "Kept F1 · kept", four times over on the review it was
   * raised from. These three were each edited once, so each is one line; the five-edit case
   * is `test/draft.spec.ts`'s, and the browser measures it on review 42.
   */
  it('lists the developer’s edits, one line a finding', async () => {
    const page = await open(17)
    /* The page below the header, whose facts line counts the lines the change touched. */
    const text = page.text().replace(page.find('[data-testid="review-header"]').text(), '')
    expect(text).toContain('Your edits to this draft')
    expect(text).toContain('Edited F1 · first sentence')
    expect(text).toContain('Regraded F3 · Blocker to Should')
    expect(text).toContain('Set aside F6 · rename suggestion')
    expect(page.findAll('.edit')).toHaveLength(3)
    /* Nothing changed twice here, so nothing claims it did. */
    expect(text).not.toContain('changed')
  })

  /*
   * **The findings held back are rows, not paragraphs.** The claim is behind the row, the
   * severity is a word, and nothing on the row grades the finding: this is the list of what
   * the developer has decided *not* to post, and a red blocker on it would be telling them
   * to be afraid of something they have already settled.
   */
  it('draws the findings held back as rows, grouped and counted', async () => {
    const page = await open(17)
    const text = page.text()
    expect(text).toContain('Held back · 3 findings')
    /* Board A8's order: the question above the nits. */
    expect(page.findAll('.held-group').map(group => group.text()))
      .toEqual(['1 question', '2 nits'])
    expect(page.findAll('.held-row')).toHaveLength(3)

    const first = page.findAll('.held-row')[0]!
    expect(first.find('.cell--key').text()).toBe('F7')
    expect(first.find('.cell--severity').text()).toContain('question')
    expect(first.find('.cell--line').text())
      .toContain('Is the 24-hour ceiling the ticket\'s number or the queue\'s?')
    expect(first.attributes('aria-expanded')).toBe('false')
    /* No severity tag and no severity colour anywhere in the panel. */
    expect(page.find('.held').findAll('.tag')).toHaveLength(0)
  })

  /*
   * **That a row opens, and nothing more.** One-row-at-a-time, the `aria-controls` pairing
   * and the detail's contents are the panel's own rule and are asserted on the panel, in
   * `test/held-back-rows.nuxt.spec.ts`. This is the page test, so it asserts the one thing
   * only the page can answer: that the panel is mounted against the draft's own record and
   * opens against it. Raised by review, which found the same four facts in both files.
   */
  it('opens a held-back row against the draft’s own record', async () => {
    const page = await open(17)
    await page.findAll('.held-row')[0]!.trigger('click')
    expect(page.find('.held-opened').text()).toContain('config/webhooks.php:31')
  })

  it('records an edit and updates the checks without a reload', async () => {
    const page = await open(17)
    expect(page.text()).not.toContain('F3 · wording')

    await viewTab(page, 'Edit').trigger('click')
    const field = page.find('textarea#draft-body')
    await field.setValue(
      (field.element as HTMLTextAreaElement).value.replace(
        'I reverted the retry and',
        'Reverting the retry, and',
      ),
    )
    await click(page, 'Save the draft')

    expect(page.text()).toContain('Saved. Your edit to a finding counts as feedback.')
    expect(page.text()).toContain('F3 · wording')
  })

  /*
   * **The header's action is the sign-off, bound as the page's button was.** Once signed off
   * the review waits on the session rather than on the developer, so the header draws no
   * action at all — which is how "will not sign off twice" holds now: there is nothing left
   * to press, not a greyed-out button.
   */
  it('signs off with the chosen event, and will not sign off twice', async () => {
    const page = await open(17)
    await page.find('input[name="event"][value="comment"]').setValue(true)
    await signOff(page).trigger('click')
    await settle(page)

    expect(page.text()).toContain(
      'Signed off. Will be posted as "Comment" — waiting for an agent to post it.',
    )
    expect(page.text()).toContain('An agent posts it under your name')
    expect(signOff(page).exists()).toBe(false)
    expect(page.findAll('button').some(one => one.text().startsWith('Sign off'))).toBe(false)
  })

  /* DEV-2124: GitHub takes only a comment from the author, so nothing else is on offer. */
  it('offers only a comment on a self-review, and says that it is one', async () => {
    const mine = { review_id: 41, whose: 'yours' as const, author: 'me', why_unknown: null }
    await resetDesk({ whose: { 41: mine } })
    const page = await open(41)
    const events = page.findAll('input[name="event"]')
    expect(events.map(one => one.attributes('value'))).toEqual(['comment'])
    expect(page.find('[data-testid="self-review"]').text()).toBe('Self-review')
    expect(page.find('.verdict').text()).toContain('GitHub takes only a comment')
    expect(page.find('.action-under').text()).toContain('needs no sign-off')
    expect(page.text(), 'its lint fails').toContain('Waits for the linter.')
    expect(page.text()).not.toContain('Ready to post.')
    expect(page.text()).not.toContain('Ticket what is left, and sign off')

    await signOff(page).trigger('click')
    await settle(page)
    expect(page.text()).toContain('Will be posted as "Comment"')
  })

  it('offers all three on somebody else’s, and says when GitHub did not answer', async () => {
    const page = await open(41)
    expect(page.findAll('input[name="event"]')).toHaveLength(3)
    expect(page.find('[data-testid="self-review"]').exists()).toBe(false)
    expect(page.text()).toContain('Ticket what is left, and sign off')

    const silent = { review_id: 41, whose: 'unknown' as const, author: null, why_unknown: 'x' }
    await resetDesk({ whose: { 41: silent } })
    const unsure = await open(41)
    expect(unsure.findAll('input[name="event"]')).toHaveLength(3)
    expect(unsure.find('.verdict').text()).toContain('counts as somebody else’s')
    expect(unsure.find('[data-testid="self-review"]').exists()).toBe(false)
  })

  it('will not sign off a draft with unsaved changes', async () => {
    const page = await open(17)
    await viewTab(page, 'Edit').trigger('click')
    await page.find('textarea#draft-body').setValue('Replaced entirely.')
    await page.vm.$nextTick()

    expect(page.text()).toContain('Save or discard your changes before signing off.')
    expect(signOff(page).attributes('disabled')).toBeDefined()
    /* And the disabled button says why, by the sentence beside the verdict. */
    expect(signOff(page).attributes('aria-describedby')).toBe('sign-off-why')
    expect(page.find('#sign-off-why').text()).toContain('Save or discard your changes')
  })

  /* The verdict is three radios under one legend: one of three, and the same `event`. */
  it('offers the verdict as three segments, the record’s event chosen', async () => {
    const page = await open(17)
    const radios = page.findAll('fieldset.verdict input[type="radio"]')
    expect(radios.map(one => (one.element as HTMLInputElement).value))
      .toEqual(['request_changes', 'comment', 'approve'])
    expect(page.find('fieldset.verdict legend').text()).toBe('Post as')
    expect((page.find('input[value="request_changes"]').element as HTMLInputElement).checked).toBe(true)
  })

  /*
   * DEV-870: "approve" is GitHub's word for one of three review kinds, and the screen's
   * word for what the developer does is "sign off". The two read as one thing when the
   * button said "Approve and post" above a control offering "Approve" — signing off a
   * comment review read as "approve as Comment".
   *
   * Asserted over the screen's own copy rather than over the strings that were changed: a
   * sentence added later with the wrong word in it is exactly what this is for, and a list
   * of known strings would not see it.
   *
   * **Two regions are subtracted, and both are deliberate.** The event control holds
   * GitHub's three names, which is the whole point. The preview pane holds the agent's
   * review body, which comes from the record and is not this screen's wording — a fixture
   * that said "approve once F1 is fixed" would otherwise fail here and send whoever reads
   * the failure to the wrong file.
   *
   * **It covers the `ready` draft, which is the state this screen is for.** The notice
   * shown when a write is refused quotes the server, which says "an approved draft is what
   * the review session reads and posts" (`crates/server/src/api.rs`); DEV-870 leaves the
   * server's own prose alone, so a state that shows it is out of this assertion's reach
   * rather than silently passing it.
   */
  it('uses "approve" nowhere in the draft page’s own copy but in the event control', async () => {
    const page = await open(17)
    const control = page.find('fieldset.verdict')

    /* The control still offers GitHub's three, under a legend that names what they are. */
    expect(control.text()).toContain('Approve')
    expect(control.text()).toContain('Request changes')
    expect(control.text()).toContain('Comment')
    expect(control.find('legend').text()).toBe('Post as')

    /*
     * **Scoped to what the developer presses and reads as a label**, rather than to every
     * character on the page. The rule is that the dashboard calls this signing off and
     * GitHub calls it approving, and conflating the two makes a developer think the button
     * approves the pull request — so what must not say "approve" is the thing they press.
     *
     * It was every character until DEV-878, which added "Ticket what is left, and sign
     * off": the contract calls that operation `ticketRestAndApprove`, and the sentence
     * explaining it has to name the event the session will post, exactly as the control
     * does. Widening the exemption to one more string would have been the third exemption;
     * saying what the rule is actually about is better than listing what it is not.
     */
    /*
     * The verdict's own labels are the event control, which is the one exemption: they are
     * `label`s now that the control is three radios (DEV-1329) rather than a select's options.
     */
    const pressable = page.findAll('button, label, h1, h2, .rd-label')
      .filter(one => !control.element.contains(one.element))
      .map(one => one.text())
      .join(' · ')
    expect(pressable).not.toMatch(/approv/i)
    expect(pressable).toContain('Sign off and post')
    expect(pressable).toContain('Ticket what is left, and sign off')
  })

  /*
   * **Round 2's state, S16** (DEV-1329). `globex/portal#2316` round 2 carries F1 from round 1,
   * still open: the header names the round, the side column says what became of round 1's
   * findings, and the third view is the commits since round 1. (F1 has no hunk, so no
   * thread: the carried row is `test/draft-threads.nuxt.spec.ts`'s.)
   */
  it('draws a later round as S16: its name, since round 1, and the carried thread', async () => {
    const page = await open(61)

    expect(signOff(page).text()).toContain('Sign off round 2 and post')
    expect(page.find('[data-testid="since-round"]').text()).toContain('Since round 1')
    expect(page.find('[data-testid="since-round"]').text()).toContain('F1 asked again.')
    expect(page.find('.sign-off-note').text()).toContain('An agent posts round 2 under your name')

    expect(page.findAll('[role="tab"]').map(one => one.text())).toContain('Changes since round 1')
    await viewTab(page, 'Changes since round 1').trigger('click')
    expect(page.find('.changes').text()).toContain('round 1’s head and this round’s')
  })

  /* A first round draws none of it. */
  it('draws no Since section on a first round', async () => {
    const page = await open(41)
    expect(page.find('[data-testid="since-round"]').exists()).toBe(false)
    expect(signOff(page).text()).toContain('Sign off and post')
  })

  it('asks for a note before sending a draft back, and keeps it when refused', async () => {
    const page = await open(17)
    await click(page, 'Send back with a note')

    const field = page.find('textarea#send-back-note')
    expect(field.exists()).toBe(true)
    expect(page.find('label[for="send-back-note"]').exists()).toBe(true)

    await click(page, 'Send back')
    expect(page.text()).toContain('A draft sent back with no note teaches it nothing.')

    await field.setValue('Fold the proof and shorten F2.')
    await click(page, 'Send back')
    expect(page.text()).toContain('Sent back. The session has the note.')
    expect(page.text()).toContain('Fold the proof and shorten F2.')
  })

  it('keeps what the developer typed when a save is refused', async () => {
    /*
     * An approved draft cannot be edited — it is what the review session posts — and a
     * refusal must not take the text away with it. DEV-862 asks for this by name: a write
     * that is refused shows why and keeps what was typed.
     */
    const page = await open(15)
    await useReviewDesk().approveDraft(15, 'comment')
    await settle(page)

    await viewTab(page, 'Edit').trigger('click')
    const field = page.find('textarea#draft-body')
    await field.setValue('An edit the record will refuse.')
    await click(page, 'Save the draft')

    expect(page.text()).toContain('cannot be edited')
    expect((page.find('textarea#draft-body').element as HTMLTextAreaElement).value)
      .toBe('An edit the record will refuse.')
  })

  it('says that the developer edited the draft, and brings the earlier one back', async () => {
    const page = await open(15)
    expect(page.find('[data-testid="draft-story"]').exists()).toBe(false)
    expect(page.text()).not.toContain('Earlier versions')
    const { data } = useReviewDesk().draft(15)
    await settle(page)
    const first = data.value!.draft.body

    await viewTab(page, 'Edit').trigger('click')
    await page.find('textarea#draft-body').setValue(`${first}\nMy own last line.\n`)
    await click(page, 'Save the draft')
    expect(page.find('[data-testid="draft-story"]').text()).toMatch(/^You edited this draft on /)

    await click(page, 'Bring back')
    expect(page.text()).toContain('Version 1 is the draft again. The one before is kept.')
    expect(page.text()).toContain('Earlier versions · 2')
    expect(page.find('[data-testid="draft-story"]').text())
      .toMatch(/^You brought back an earlier version on /)
    await viewTab(page, 'Edit').trigger('click')
    expect((page.find('textarea#draft-body').element as HTMLTextAreaElement).value).toBe(first)
  })

  it('files the held-back findings as one ticket', async () => {
    const page = await open(17)
    await click(page, 'File as one ticket for an agent')
    expect(page.text()).toContain('3 findings queued as one ticket')
    expect(page.text()).toContain('Queued as one ticket')
  })

  /*
   * **A review with no draft is a page, not a refusal**, and that is what lets step 6 of
   * the trail be a link whatever the draft status says. `GET …/draft` still answers 404;
   * what changed is that the answer is drawn inside the frame, so the trail is above it and
   * every other step is one click away. The blocking "Not on the desk" panel this used to
   * show carried no trail and no way back — the dead end the trail exists to prevent.
   */
  it('says no draft has been written, inside the frame, rather than refusing', async () => {
    const page = await shown(DraftPreview, { route: '/reviews/18/draft' })
    expect(page.text()).toContain('No draft yet.')
    expect(page.text()).toContain('No session has written a draft for this review')
    expect(page.text()).not.toContain('Not on the desk')
    /* And the trail is there, which is the whole point. */
    expect(page.findAll('.tabs a').map(one => one.attributes('href')))
      .toContain('/reviews/18')
  })

  it('says the lint has not run, rather than drawing it as failing', async () => {
    /*
     * `lint` is null until the review-craft lint has run over the body. `DraftLint`
     * requires `passes` and `checked_at`, so there is no shape of it that means "not
     * measured" — which is why the object itself is nullable, and why a screen that
     * assumed otherwise would have shown an unmeasured draft as one that fails.
     *
     * Produced by replacing the fixture's lint rather than by finding a draft that happens
     * to have none: every fixture draft was written while the field was required.
     */
    const { drafts } = loadSource()
    drafts.find(item => item.draft.review_id === 15)!.lint = null
    await resetDesk({ drafts })

    const page = await open(15)
    expect(page.text()).toContain('The review lint has not run over this body')
    expect(page.text()).not.toContain('Review lint')
  })
})

describe('the rules', () => {
  beforeEach(async () => {
    await resetDesk()
  })

  /** The repository tab with this label, from the board's own filter. */
  function tab(page: VueWrapper, startsWith: string) {
    return page.findAll('[role="radio"]').find(one => one.text().startsWith(startsWith))
  }

  it('renders the one headline figure that has a source', async () => {
    const page = await shown(Rules)
    const text = page.text()
    expect(text).toContain('rules in force')
    expect(text).toContain('of at most 20 for a repository')
  })

  /*
   * **Three of the board's four figures are null on the server today** — the replay check
   * does not exist, nothing has harvested a posted review, and no review has a second round
   * to compare. The contract made every one of them nullable for exactly this reason, and
   * the fixtures only fill two, so both states are reachable here.
   */
  it('shows a figure with no measurement as words, with the reason, never as a nought', async () => {
    const page = await shown(Rules)
    expect(page.text()).toContain('same answer on a re-run')
    expect(page.text()).toContain('Not measured yet')
    const unknown = page.findAll('.unknown').map(one => one.attributes('title'))
    expect(unknown.some(title => title?.includes('Review Desk has no replay yet'))).toBe(true)
  })

  it('says it of all three when the server answers null for all three, as it does today', async () => {
    const summary = loadSource().summary
    await resetDesk({
      summary: {
        ...summary,
        replay_matched: null,
        replay_total: null,
        findings_kept: null,
        findings_total: null,
        findings_window_days: null,
        raised_twice_on_one_pr: null,
      },
    })
    const page = await shown(Rules)
    const text = page.text()

    /* Three unmeasured, and the one that is measured is still a number. */
    expect(page.findAll('.unknown')).toHaveLength(3)
    expect(text).toContain('rules in force')
    for (const reason of [
      'no posted review has been harvested',
      'Review Desk has no replay yet',
      'no review here has a second round',
    ]) {
      expect(page.findAll('.unknown').some(one => one.attributes('title')?.includes(reason)))
        .toBe(true)
    }
    /* And nowhere does an absent measurement read as nought. */
    expect(text).not.toContain('0 of 0')
  })

  it('shows a figure the fixtures do measure as the figure', async () => {
    const page = await shown(Rules)
    /* `findings_kept` is 31 of 40 in the fixtures, so it is a number rather than a shrug. */
    expect(page.text()).toContain('31 of 40')
    expect(page.text()).toContain('findings you kept')
  })

  it('renders the proposed, in-force and going-stale groups', async () => {
    const page = await shown(Rules)
    const text = page.text()
    expect(text).toContain('Proposed')
    expect(text).toContain('waiting on you')
    expect(text).toContain('Do not raise rename-for-clarity suggestions')
    expect(text).toContain('Why it is proposed.')
    expect(text).toContain('In force')
    expect(text).toContain('A new test must fail when the fix is reverted')
    expect(text).toContain('Prevents.')
    expect(text).toContain('Going stale')
    expect(text).toContain('Legacy importer calls need the tenant guard')
  })

  /*
   * **The statement class, not a face.** This asserted "the display face" until DEV-1323:
   * under the shell `.rd-display-statement` is the sans on the S scale, and the only serif
   * left is the wordmark — which `the shell` below asserts by reading every stylesheet.
   */
  it('sets a rule’s statement as a statement and its key in the mono face', async () => {
    const page = await shown(Rules)
    const statement = page.findAll('.rd-display-statement')[0]!
    expect(statement.find('.rd-mono').text()).toMatch(/^R-\d+$/)
    expect(statement.text()).toContain('A new test must fail when the fix is reverted')
    expect(page.find('.value').classes()).toContain('value')
  })

  it('names the findings a proposal came out of, each as a place to go and look', async () => {
    const page = await shown(Rules)
    const chips = page.findAll('.chip').map(chip => chip.text())
    expect(chips.length).toBeGreaterThan(0)
    expect(chips[0]).toMatch(/^F\d+$/)
  })

  /*
   * The four-stage bar. The dispatch brief listed it as having no source; `Rule.stage` is
   * the contract's enum and this is it being drawn from the record.
   */
  it('draws how far each rule has graduated, from its stage', async () => {
    const page = await shown(Rules)
    const bars = page
      .findAll('[role="img"]')
      .filter(bar => bar.attributes('aria-label')?.includes('of 4'))
    expect(bars.length).toBeGreaterThan(0)
    expect(bars[0]!.findAll('.seg')).toHaveLength(4)

    /* R-09 is `active`: two of four, in ink. */
    const active = bars.find(bar => bar.attributes('aria-label')?.startsWith('Repository rule'))!
    expect(active.attributes('aria-label')).toContain('stage 2 of 4')
    expect(active.findAll('.seg--done')).toHaveLength(2)
    expect(active.findAll('.seg--todo')).toHaveLength(2)

    /* R-03 is `ci`: all four, and in the accent, because no model is spending tokens. */
    const check = bars.find(bar => bar.attributes('aria-label')?.startsWith('CI check'))!
    expect(check.attributes('aria-label')).toContain('stage 4 of 4')
    expect(check.findAll('.seg--now')).toHaveLength(4)

    expect(page.text()).toContain(
      'The four bars are the stages a rule moves through: noticed, repository rule, lint '
      + 'check, CI check.',
    )
  })

  it('shows the counts the stage has, and leaves out the ones nothing measured', async () => {
    const page = await shown(Rules)
    const text = page.text()
    /* A rule a review applies: raised, kept, rejected. */
    expect(text).toContain('7 raised')
    expect(text).toContain('7 kept by you')
    expect(text).toContain('0 rejected')
    /* A rule that graduated: what the check caught instead. */
    expect(text).toContain('9 caught by the check')
    expect(text).toContain('CI check')
    expect(text).toContain('Repository rule · 1 exception')
  })

  it('says when a check has graduated and a model is still raising it', async () => {
    const page = await shown(Rules)
    expect(page.text()).toContain('1 raised in a review since')
    expect(page.text()).toContain('a model is still spending tokens on it')
  })

  it('reads the provenance line as one sentence, with no gaps before its separators', async () => {
    const page = await shown(Rules)
    const line = page.findAll('.provenance').map(one => one.text())
    expect(line.length).toBeGreaterThan(0)
    for (const said of line) {
      expect(said).not.toMatch(/\s{2,}/)
      expect(said).not.toMatch(/\s·\s*$/)
    }
  })

  it('has a repository filter that changes the list', async () => {
    const page = await shown(Rules)
    expect(page.text()).toContain('In force')
    expect(page.text()).toContain('A new test must fail when the fix is reverted')

    await tab(page, 'acme/billing-api')!.trigger('click')
    await settle(page)

    expect(page.text()).toContain('A cache bust names every key the permission reaches')
    expect(page.text()).not.toContain('Do not raise rename-for-clarity suggestions')
  })

  it('promotes a proposal into the in-force list', async () => {
    const page = await shown(Rules)
    await click(page, 'Make it a rule')
    expect(page.text()).toContain('R-22 promoted')
    expect(page.text()).not.toContain('Why it is proposed.')
  })

  it('asks why before dismissing a proposal', async () => {
    const page = await shown(Rules)
    await click(page, 'Dismiss, and say why')

    const field = page.find('input#dismiss-22')
    expect(field.exists()).toBe(true)
    expect(page.find('label[for="dismiss-22"]').text()).toBe('Why is this not a rule?')

    await field.setValue('A formatter should do this.')
    await click(page, 'Dismiss the proposal')
    expect(page.text()).toContain('R-22 dismissed')
  })

  it('asks why before retiring a stale rule', async () => {
    const page = await shown(Rules)
    await click(page, 'Retire it')
    expect(page.find('input#retire-5').exists()).toBe(true)

    await page.find('input#retire-5').setValue('The importer is gone in #415.')
    await click(page, 'Retire the rule')
    expect(page.text()).toContain('R-05 retired')
    expect(page.text()).not.toContain('Going stale')
  })

  it('keeps a stale rule for another sixty days', async () => {
    const page = await shown(Rules)
    await click(page, 'Keep 60 more days')
    expect(page.text()).toContain('R-05 kept for 60 days')
    expect(page.text()).not.toContain('Going stale')
  })

  it('keeps the chosen repository when a rule action refreshes the screen', async () => {
    /*
     * A write refreshes every open read, and `listRepos` hands back a freshly mapped array
     * each time. The watcher that picks a first repository on load used to re-run on that,
     * so pressing Promote while "All repositories" was selected moved the developer back to
     * the first repository — reading a different page of rules than the one they acted on.
     */
    const page = await shown(Rules)
    await tab(page, 'All repositories')!.trigger('click')
    await settle(page)
    expect(page.text()).toContain('A cache bust names every key the permission reaches')

    await click(page, 'Make it a rule')

    expect(tab(page, 'All repositories')!.attributes('aria-checked')).toBe('true')
    expect(page.text()).toContain('R-22 promoted')
  })

  /** The Rules screen with this rulebook, and no rules of the record's own. */
  async function withRulebook(rulebook: RulesPage['rulebook']) {
    await resetDesk({ rules: [], repos: [], rulebook })
    return shown(Rules)
  }

  it('shows the rules in the rulebook, and sends the developer there to decide', async () => {
    const rule = {
      key: 'R7', statement: 'Fix every copy', prevents: 'a sibling left broken',
      scope: 'everywhere', stages: ['design', 'review'] as Array<'design' | 'review'>,
      evidence: 8, applied: 1, hindered: 0,
    }
    const page = await withRulebook({
      url: 'http://127.0.0.1:4778', problem: null, active: [rule],
      proposed: [{ ...rule, key: 'R8', scope: 'portal', statement: 'Name every route' }],
    })
    const text = page.text()
    expect(text).toContain('Fix every copy')
    expect(text).toContain('Only portal')
    expect(text).toContain('applied 1 time ')
    expect(text).not.toContain('No rules yet')
    expect(page.find('a[href="http://127.0.0.1:4778"]').exists()).toBe(true)
    expect(page.findAll('button').some(one => /Promote|Not a rule/.test(one.text()))).toBe(false)
  })

  it('says a rulebook could not be read, and never as no rules', async () => {
    const page = await withRulebook({
      url: 'http://127.0.0.1:4778', problem: 'it is locked', active: [], proposed: [],
    })
    expect(page.text()).toContain('The rulebook could not be read: it is locked')
    expect(page.text()).not.toContain('None yet')
    expect(page.text()).not.toContain('No rules yet')
  })

  it('reads as nothing learned yet when there are no rules at all', async () => {
    await resetDesk({ rules: [], repos: [] })
    const page = await shown(Rules)
    const text = page.text()
    expect(text).toContain('No rules yet')
    expect(text).toContain('A rule comes out of a finding you kept')
    expect(page.find('.notice--blocked').exists()).toBe(false)
  })
})

describe('every error code in the contract has its own state on screen', () => {
  /*
   * DEV-862 asks that no code be swallowed. `test/api.spec.ts` reaches all eight — the
   * contract's six, plus the two it cannot describe — and this is what each one becomes on
   * a screen. The three that mean different things to the developer read differently: one
   * is their machine, one is the record, one is what they typed.
   */
  const CODES: Array<[string, number, string, string]> = [
    ['store_unavailable', 500, 'the database could not be opened',
      'Review Desk could not read its database'],
    ['github_unavailable', 502, 'gh is not installed',
      'A read of GitHub could not be made'],
    ['not_found', 404, 'no review with id 1', 'Not on the desk'],
    ['conflict', 409, 'this draft is approved', 'The record is not in that state'],
    ['bad_request', 400, 'this operation needs a JSON body', 'That was refused'],
    ['invalid_value', 400, '"nonsense" is not a commit hash', 'That was refused'],
  ]

  beforeEach(() => {
    useDeskSource('api')
  })

  afterEach(async () => {
    vi.unstubAllGlobals()
    await resetDesk()
  })

  it.each(CODES)('%s reads as "%s"', async (code, status, message, heading) => {
    vi.stubGlobal('fetch', vi.fn(() =>
      Promise.resolve({
        ok: false,
        status,
        headers: new Headers(),
        text: () => Promise.resolve(JSON.stringify({ code, message })),
      } as Response)))

    const page = await shown(Inbox)
    expect(page.text()).toContain(heading)
    /* The server's own words, never swallowed in favour of a heading. */
    expect(page.text()).toContain(message.replace(/^./, first => first.toUpperCase()))
    expect(button(page, 'Retry')).toBeDefined()
  })

  it('refuses to trust a code the contract does not declare', async () => {
    vi.stubGlobal('fetch', vi.fn(() =>
      Promise.resolve({
        ok: false,
        status: 418,
        headers: new Headers(),
        text: () => Promise.resolve(JSON.stringify({ code: 'teapot', message: 'I am a teapot' })),
      } as Response)))

    const page = await shown(Inbox)
    expect(page.text()).toContain('Something else is answering')
    expect(page.text()).not.toContain('teapot')
  })
})

describe('a page on a Mac without the records', () => {
  /*
   * Millryte answers there when it cannot pass a request on, or lost the answer. Its sentences
   * say what became of the request, so the page adds nothing to them. This one begins with a
   * Mac's name, which must not be written another way.
   */
  const SAID = 'studio-mac says: <b>It is asleep.</b>'
  const NOT_KNOWN = 'It is not known whether this was recorded. Load the page again and look.'
  const LINK = 'https://github.com/acme/portal/pull/412'

  /** Every read answers with an empty desk, and every change with this. */
  function changesAnswer(change: () => Promise<Response>) {
    vi.stubGlobal('fetch', vi.fn((_url: string, init?: RequestInit) => init?.method === 'POST'
      ? change()
      : Promise.resolve(new Response(JSON.stringify({
          totals: { items: 0, repos: 0 },
          briefs_to_confirm: [],
          drafts_to_approve: [],
          author_replies: [],
          own_prs_without_reviewer: [],
          proposed_rules: [],
          in_progress: [],
          awaiting_session: [],
          posted_awaiting_author: [],
          handled_without_you: { window_days: 7 },
          reviews: [],
        })))))
  }
  const says = (word: string, status = 502) =>
    Promise.resolve(new Response(`${SAID}\n`, { status, headers: { 'Millryte-Says': word } }))

  /** Ask for a review of this link, and read what the field says. */
  async function askForAReview() {
    const page = await shown(Inbox)
    await page.find('input#start-empty').setValue(LINK)
    await click(page, 'Start')
    return {
      text: page.find('#start-empty-refusal').text(),
      link: (page.find('input#start-empty').element as HTMLInputElement).value,
      again: button(page, 'Start')!.attributes('disabled') === undefined,
    }
  }

  beforeEach(() => {
    useDeskSource('api')
  })

  afterEach(async () => {
    vi.unstubAllGlobals()
    await resetDesk()
  })

  it.each(['unreachable', 'not_done', 'done', 'unknown', 'a_later_word'])(
    'a read answered with %s says so in Millryte’s words, without a command', async (word) => {
      vi.stubGlobal('fetch', vi.fn(() => says(word, 503)))
      const page = await shown(Inbox)
      const notice = page.find('.notice--blocked')
      expect(notice.find('.problem-heading').text()).toBe('This page cannot be loaded right now')
      expect(notice.text()).toContain(SAID)
      expect(notice.find('code').exists()).toBe(false)
      expect(page.text()).not.toContain('Review Desk is not answering')
      expect(button(page, 'Retry')).toBeDefined()
    })

  it('a read answered with no_right shows Millryte’s words', async () => {
    vi.stubGlobal('fetch', vi.fn(() => says('no_right', 403)))
    expect((await shown(Inbox)).text()).toContain('<b>It is asleep.</b>')
  })

  it.each([
    ['unreachable', true],
    ['not_done', true],
    ['done', false],
    ['unknown', false],
    ['a_later_word', false],
  ])('a change answered with %s shows only that, keeps the link, and may go again: %s',
    async (word, again) => {
      changesAnswer(() => says(word))
      expect(await askForAReview()).toEqual({ text: SAID, link: LINK, again })
    })

  it('a change answered with no_right shows only that', async () => {
    const text = 'This Mac may not sign off. You can allow that in Millryte on Tower. Nothing was done.'
    changesAnswer(() => Promise.resolve(
      new Response(text, { status: 403, headers: { 'Millryte-Says': 'no_right' } })))
    expect(await askForAReview()).toMatchObject({ text, link: LINK })
  })

  it('a change without an answer is not known, on one Mac too', async () => {
    changesAnswer(() => Promise.reject(new TypeError('Failed to fetch')))
    expect(await askForAReview())
      .toEqual({ text: `Review Desk did not answer. ${NOT_KNOWN}`, link: LINK, again: false })
  })

  it('a change with an answer nobody can read is not known either', async () => {
    changesAnswer(() => Promise.resolve(new Response('<html>Bad Gateway</html>', { status: 502 })))
    const { text, again } = await askForAReview()
    expect(text).toBe('Review Desk answered 502 in a shape this dashboard does not know. Something '
      + `other than Review Desk may be answering on this address. ${NOT_KNOWN}`)
    expect(again).toBe(false)
  })

  it('a read that nobody can read does not speak of recording', async () => {
    vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(new Response('<html></html>', { status: 502 }))))
    const text = (await shown(Inbox)).text()
    expect(text).toContain('Something else is answering')
    expect(text).not.toContain('recorded')
  })

  it('where the app says that no server runs, nothing was recorded', async () => {
    changesAnswer(() => Promise.resolve(new Response(
      'Review Desk is not running. Start it from the Millryte menu.\n', { status: 503 })))
    expect(await askForAReview()).toEqual({
      text: 'Review Desk is not running. Start it from the Millryte menu. Nothing was recorded.',
      link: LINK,
      again: true,
    })
  })
})

describe('a read that is still in flight', () => {
  /*
   * A read that never answers, which is what a slow one looks like for as long as it
   * lasts. Sample mode cannot be caught in this state — it resolves in a microtask, inside
   * the mount — so this reads the real API with a `fetch` that is still waiting.
   */
  /*
   * **Every read still waiting is answered, not the last one.** The Pull requests list reads
   * the finished reviews as well as the inbox (DEV-1325, its *Done* tab), so the inbox is no
   * longer the last request made; answering only the newest left it waiting for ever.
   */
  let waiting: Array<(body: string) => void> = []
  const answer = (body: string) => {
    for (const resolve of waiting.splice(0)) resolve(body)
  }

  beforeEach(() => {
    useDeskSource('api')
    waiting = []
    vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => {
      waiting.push((body: string) =>
        resolve({ ok: true, status: 200, headers: new Headers(), text: () => Promise.resolve(body) } as Response))
    })))
  })

  afterEach(async () => {
    vi.unstubAllGlobals()
    await resetDesk()
  })

  it('reserves the space and says what it is reading', async () => {
    const page = await shown(Inbox)

    expect(page.text()).toContain('Reading the queue…')
    expect(page.find('[role="status"][aria-live="polite"]').exists()).toBe(true)
    /*
     * The reserved height is the point: without it the content lands and everything below
     * it jumps, which DEV-862 calls out by name.
     */
    expect(page.find('.loading').exists()).toBe(true)

    answer(JSON.stringify({
      totals: { items: 0, repos: 0 },
      briefs_to_confirm: [],
      drafts_to_approve: [],
      author_replies: [],
      own_prs_without_reviewer: [],
      proposed_rules: [],
      in_progress: [],
      awaiting_session: [],
      posted_awaiting_author: [],
      handled_without_you: { window_days: 7 },
    }))
    await settle(page)

    expect(page.text()).not.toContain('Reading the inbox…')
    expect(page.text()).toContain('Nothing here yet')
  })
})

describe('the server stops while a page is open', () => {
  /*
   * The one state sample mode cannot produce: it is always answering. So this reads the
   * real API with a `fetch` that fails, which is exactly what a stopped `review-desk serve`
   * looks like from the page.
   */
  let answering = false

  beforeEach(() => {
    useDeskSource('api')
    vi.stubGlobal('fetch', vi.fn(() => {
      if (!answering) return Promise.reject(new TypeError('Failed to fetch'))
      return Promise.resolve({
        ok: true,
        status: 200,
        headers: new Headers(),
        text: () =>
          Promise.resolve(
            JSON.stringify({
              totals: { items: 0, repos: 0 },
              briefs_to_confirm: [],
              drafts_to_approve: [],
              author_replies: [],
              own_prs_without_reviewer: [],
              proposed_rules: [],
              in_progress: [],
              awaiting_session: [],
              posted_awaiting_author: [],
              handled_without_you: { window_days: 7 },
            }),
          ),
      } as Response)
    }))
  })

  afterEach(async () => {
    vi.unstubAllGlobals()
    answering = false
    await resetDesk()
  })

  it('says Review Desk is not answering, and names the command that starts it', async () => {
    const page = await shown(Inbox)
    const text = page.text()

    expect(text).toContain('Review Desk is not answering')
    expect(text).toContain('Nothing is listening on this address')
    expect(text).toContain('review-desk serve')
    /*
     * Not "the database is unreadable". That is `store_unavailable`, and it means Review
     * Desk is broken — sending the developer to debug a database when they have simply not
     * started the server.
     */
    expect(text).not.toContain('could not read its database')
    /* And not a blank page. */
    expect(page.find('.notice--blocked').exists()).toBe(true)
  })

  it('offers invented records to look at, since the binary is not running', async () => {
    /*
     * Only useful at this moment, and only in a development build: a developer who has not
     * started the binary can still see a screen. A built dashboard has no fixtures to
     * switch to, so the control is compiled out with them.
     */
    const page = await shown(Inbox)
    expect(button(page, 'Use sample records')).toBeDefined()
  })

  it('offers a retry that works once the server is back', async () => {
    const page = await shown(Inbox)
    expect(button(page, 'Retry')).toBeDefined()

    /* The developer starts the server, then clicks the retry. */
    answering = true
    await click(page, 'Retry')

    expect(page.text()).not.toContain('Review Desk is not answering')
    expect(page.text()).toContain('Nothing here yet')
  })
})

/**
 * "Requested, not started": the queue's one group for a pull request nobody has.
 *
 * **Two kinds of row since DEV-996**: a round Review Desk holds that no session is working
 * on, and a review GitHub has asked for that no round exists of at all. The second is the
 * larger half of the gap — the Locus dispatcher sees a request before any session opens a
 * round and queues it until a slot frees — and it is drawn by the same subtraction, so
 * every claim below is about both.
 *
 * DEV-994. Every other group asks a question of a review — is this brief unconfirmed, is
 * this draft ready, has the author said something, is a layer running, has it posted — and
 * a round opened and not written to answers none of them. So it was in no group at all, and
 * the queue said nothing about a review that had been requested.
 *
 * **This is where "drawn in exactly one group" is asserted**, because *drawn* is this
 * page's word. The five arrays above the group overlap on purpose — a posted review whose
 * author has replied is in two of them, which the contract's `Inbox` describes as a join —
 * so the server can only promise that every pull request on the desk is in some array and
 * that the new one overlaps none. One pull request, one row is this page's rule, and
 * `crates/server/tests/requested.rs` carries the other half.
 */
describe('a pull request nobody has picked up', () => {
  /*
   * **The fixtures back, before each test.** This block had none, and the tests that
   * change the source were all at the end of it — so the ones at the top read whatever the
   * previous `describe` had left behind, which held while nothing in between wrote. DEV-996
   * adds tests that replace `review_requests` in the middle of the block, and without this
   * the three after them would have been asserting against a withdrawn request and passing
   * for the wrong reason: "1 not started" is true of a source with the request taken out
   * of it as well as of one where the group is right.
   */
  beforeEach(async () => {
    await resetDesk()
  })

  /** The review the fixtures hold with nothing written to it: `acme/portal#421`. */
  const UNSTARTED = 70

  /** The rows under a heading, whatever group drew them. */
  function rowsUnder(page: VueWrapper, heading: string) {
    const group = page.findAll('section').find(one => one.text().startsWith(heading))
    return group ? group.findAll('.queue-line') : []
  }

  /** The group headings the page draws, in the order it draws them. */
  function headings(page: VueWrapper) {
    return page.findAll('h2').map(one => one.text())
  }

  it('draws it under Requested, not started, below With the agent', async () => {
    const page = await shown(Inbox)

    const drawn = rowsUnder(page, 'Requested, not started')
    expect(drawn, 'the untouched round, and the request nothing has opened')
      .toHaveLength(2)
    const round = drawn.find(row => row.text().includes('#421'))!
    expect(round.text()).toContain('Waiting for an agent')
    expect(round.text()).toContain('no session is working on it')
    /*
     * **The row links the round**, which is the newest and the only one this group holds
     * of that pull request — and it links the review rather than offering to start a
     * session, because Review Desk does not dispatch.
     */
    expect(round.find('.row').attributes('href'))
      .toBe(`/reviews/${UNSTARTED}`)
    expect(round.text(), 'the repository and the round, on the row’s own line')
      .toContain('acme/portal · round 1')

    /*
     * **Below "With the agent" and above "Waiting on the author"**, which is the order the
     * page reads in: who has this — you, the agent, nobody, the author.
     */
    const order = headings(page)
    expect(order.indexOf('Requested, not started'))
      .toBeGreaterThan(order.indexOf('With the agent'))
    expect(order.indexOf('Requested, not started'))
      .toBeLessThan(order.indexOf('Waiting on the author'))
  })

  it('draws a review GitHub asked for that no round exists of', async () => {
    /*
     * **DEV-996, and the larger half of the gap this group was built for.** The Locus
     * dispatcher sees a GitHub review request before any session opens a round and queues
     * it until a slot frees — hours, or forever if the dispatcher is down — and for that
     * whole time the pull request was on GitHub, in the dispatcher, and on no page here.
     * On 15 October 2026 the queue drew 7 pull requests against 9 requests on GitHub.
     */
    const page = await shown(Inbox)
    const row = rowsUnder(page, 'Requested, not started')
      .find(one => one.text().includes('#104'))!
    expect(row, 'the request is drawn in the same group as the rounds').toBeDefined()

    /*
     * **No round, said rather than drawn as a hole.** Nobody has opened one, which is the
     * whole of what the row reports — and the line that draws "round 1" for a round would
     * have read "round null" here, which TypeScript cannot refuse.
     */
    expect(row.find('.meta-text').text())
      .toBe('acme/billing-api')
    expect(row.text()).toContain('no round has been opened')
    /* *Not started*, the sidebar's word for a request with no round (DEV-1325, review F4). */
    expect(row.text()).toContain('Not started')

    /*
     * **The pull request is the way out, and the only one.** There is no review page to
     * open — the row must not link `/reviews/null/understand`, which is a string a
     * template literal builds happily and a page does not serve — and no ticket, because a
     * ticket reaches the record when a session opens a round and says what it is for.
     */
    const link = row.find('.row')
    expect(link.attributes('href')).toBe('https://github.com/acme/billing-api/pull/104')
    expect(link.attributes('target')).toBe('_blank')
    expect(row.text()).toContain('Open on GitHub')
    expect(page.html()).not.toContain('/reviews/null')

    /* And how long it has waited, from when GitHub asked rather than when it was told. */
    expect(row.text()).toMatch(/\d+ days? ago/)
    expect(row.text()).not.toContain('no time recorded')
  })

  it('selects the pull request the address names, in the tab that draws it', async () => {
    /*
     * **DEV-1373: the sidebar's way in for a row with no round.** `?pr=` names no tab, so the
     * list opens the one that draws the row — *Being reviewed* for a request nobody started —
     * and the preview draws it rather than the first row.
     */
    const page = await shown(Inbox, { route: '/?pr=acme%2Fbilling-api%23104' })
    /* The tab follows the replaced address, which lands a few ticks after the first read. */
    await vi.waitFor(() =>
      expect(page.find('[role="tab"][aria-selected="true"]').text()).toMatch(/^Being reviewed/))
    const selected = page.findAll('#panel-reviewing .queue-line--selected')
    expect(selected).toHaveLength(1)
    expect(selected[0]!.text()).toContain('#104')
    expect(page.find('[data-testid="list-preview"]').attributes('aria-label')).toBe('#104, previewed')
  })

  it('takes the address’s pull request once, so the find field cannot move the tab', async () => {
    /*
     * Self-review round 1, F1 and F2. The tab was worked out from `?pr=` on every render, over
     * rows the find field narrows, so typing `409` flipped the list to an empty *Waiting on
     * you*; and the address kept `?pr=` after `J`, so clicking that sidebar row again was a
     * navigation to where the reader already was. Taken once and replaced, it is neither.
     */
    const page = await shown(Inbox, { route: '/?pr=acme%2Fbilling-api%23104' })
    await vi.waitFor(() => {
      const query = page.vm.$router.currentRoute.value.query
      expect(query.pr, 'the ask is taken').toBeUndefined()
      expect(query.view, 'and the tab it found is the address now').toBe('reviewing')
    })

    await page.find('input#start').setValue('409')
    await settle(page)
    expect(page.find('[role="tab"][aria-selected="true"]').text()).toMatch(/^Being reviewed/)
  })

  it('lifts a repository filter that hides the pull request the address asks for', async () => {
    /* Self-review round 2, F3: the ask was never found, and the click went nowhere. */
    const page = await shown(Inbox)
    await page.findAll('[role="radio"]').find(one => one.text().startsWith('acme/portal'))!.trigger('click')
    await settle(page)
    await page.vm.$router.push('/?pr=acme%2Fbilling-api%23104')
    await vi.waitFor(async () => {
      await settle(page)
      expect(page.findAll('[role="radio"]').find(one => one.text() === 'All repositories')!
        .attributes('aria-checked')).toBe('true')
      expect(page.find('#panel-reviewing .queue-line--selected').text()).toContain('#104')
    }, { timeout: 5000 })
  }, SLOW_ROUTE_MS)

  it('clears find text that hides the pull request the address asks for', async () => {
    /* Self-review round 2, F6: the first row was selected and previewed in its place. */
    const page = await shown(Inbox)
    await page.find('input#start').setValue('409')
    await settle(page)
    await page.vm.$router.push('/?pr=acme%2Fbilling-api%23104')
    await vi.waitFor(async () => {
      await settle(page)
      expect((page.find('input#start').element as HTMLInputElement).value).toBe('')
      expect(page.find('#panel-reviewing .queue-line--selected').text()).toContain('#104')
    }, { timeout: 5000 })
  }, SLOW_ROUTE_MS)

  it('drops an ask nothing took when a tab is chosen', async () => {
    /* Self-review round 2, F4: it rode along on every tab the reader chose. */
    const page = await shown(Inbox, { route: '/?pr=acme%2Fportal%2399999' })
    await page.findAll('[role="tab"]').find(one => one.text().startsWith('Being reviewed'))!.trigger('click')
    await vi.waitFor(async () => {
      await settle(page)
      const query = page.vm.$router.currentRoute.value.query
      expect(query.pr).toBeUndefined()
      expect(query.view).toBe('reviewing')
    }, { timeout: 5000 })
  }, SLOW_ROUTE_MS)

  it('drops an ask no tab holds, so the repository filter can still be chosen', async () => {
    /*
     * Self-review round 3: the ask was never dropped, so the watch that lifts a hiding filter
     * reset every repository the reader chose back to *All*.
     */
    const page = await shown(Inbox, { route: '/?pr=acme%2Fportal%2399999' })
    await vi.waitFor(async () => {
      await settle(page)
      expect(page.vm.$router.currentRoute.value.query.pr).toBeUndefined()
    }, { timeout: 5000 })
    await page.findAll('[role="radio"]').find(one => one.text().startsWith('acme/billing-api'))!.trigger('click')
    await settle(page)
    await settle(page)
    expect(page.findAll('[role="radio"]').find(one => one.text().startsWith('acme/billing-api'))!
      .attributes('aria-checked')).toBe('true')
  }, SLOW_ROUTE_MS)

  it('keeps the repository filter for an ask that is not on the desk', async () => {
    const page = await shown(Inbox)
    await page.findAll('[role="radio"]').find(one => one.text().startsWith('acme/billing-api'))!.trigger('click')
    await settle(page)
    await page.vm.$router.push('/?pr=acme%2Fportal%2399999')
    await vi.waitFor(async () => {
      await settle(page)
      expect(page.vm.$router.currentRoute.value.query.pr).toBeUndefined()
    }, { timeout: 5000 })
    expect(page.findAll('[role="radio"]').find(one => one.text().startsWith('acme/billing-api'))!
      .attributes('aria-checked')).toBe('true')
  }, SLOW_ROUTE_MS)

  it('selects the first row when the address names a pull request no tab draws', async () => {
    const page = await shown(Inbox, { route: '/?pr=acme%2Fportal%2399999' })
    expect(page.find('[role="tab"][aria-selected="true"]').text()).toMatch(/^Waiting on you/)
    expect(page.findAll('#panel-waiting .queue-line--selected')).toHaveLength(1)
  })

  it('draws no second row for a pull request another group already holds', async () => {
    /*
     * **The state the invariant is most easily broken by.** GitHub drops a review request
     * when a review is posted and adds it again when the author pushes, so a request
     * standing on a pull request another group holds is ordinary — `#412` has a brief
     * waiting on the developer under "Needs you", and a request recorded *after* its round
     * opened is outstanding by the record's own reading. The round's row is the row.
     */
    await resetDesk({
      review_requests: [
        { repo: 'acme/portal', pr: 412, requested_at: '2026-10-14T08:00:00Z', withdrawn_at: null },
      ],
    })
    const page = await shown(Inbox)

    const rows = [
      ...rowsUnder(page, 'Waiting on you'),
      ...rowsUnder(page, 'With the agent'),
      ...rowsUnder(page, 'Requested, not started'),
      ...rowsUnder(page, 'Waiting on the author'),
    ].filter(row => /#412(?![0-9])/.test(row.text()))
    expect(rows, 'one pull request, one row, whatever is recorded about it')
      .toHaveLength(1)
    expect(rows[0]!.text()).toContain('Brief ready')
  })

  it('draws nothing for a request a round has already answered', async () => {
    /*
     * The ticket's fourth acceptance criterion, at the page. `#412`'s round opened on 8
     * October; a request made the day before is answered by it, and the queue has one row
     * for the pull request either way — but the record says the ask was met, which is what
     * keeps `review requested` from being a second row waiting for ever.
     */
    await resetDesk({
      review_requests: [
        { repo: 'acme/portal', pr: 412, requested_at: '2026-10-07T08:00:00Z', withdrawn_at: null },
      ],
    })
    const page = await shown(Inbox)

    expect(rowsUnder(page, 'Requested, not started')
      .filter(row => row.text().includes('#412')))
      .toHaveLength(0)
  })

  it('draws nothing for a request GitHub has withdrawn', async () => {
    /* The ticket's third acceptance criterion: nobody is asking for this review now. */
    await resetDesk({
      review_requests: [
        {
          repo: 'acme/billing-api',
          pr: 104,
          requested_at: '2026-10-12T16:40:00Z',
          withdrawn_at: '2026-10-14T09:00:00Z',
        },
      ],
    })
    const page = await shown(Inbox)

    expect(page.text()).not.toContain('#104')
  })

  it('dates the row from when the round was requested', async () => {
    const page = await shown(Inbox)
    const row = rowsUnder(page, 'Requested, not started')[0]!

    /*
     * The fixture's round opened on 13 October 2026, which is days ago whenever this runs
     * against the fixtures' clock. **Never "no time recorded"**: `requested_at` is when the
     * round was opened and the record stamps every round, so this is the one group whose
     * age cell can never be absent.
     */
    expect(row.text()).toMatch(/\d+ days? ago/)
    expect(row.text()).not.toContain('no time recorded')
  })

  it('is not counted in the pull requests that need you', async () => {
    const page = await shown(Inbox)

    /*
     * **The headline is what asks the developer for something**, and this group asks for
     * nothing — it reports that the work has not been picked up, and the one thing the
     * developer cannot do about that is pick it up. The count is `totals.items`, which the
     * server leaves this group out of.
     */
    expect(tabCount(page, 'Waiting on you')).toBe(7)
    /*
     * And its own group counts it, under *Being reviewed* — the sidebar's group, which
     * holds both kinds of row. Two since DEV-996: the untouched round and the request nobody
     * has opened, which asks the developer for nothing either — Review Desk does not dispatch.
     */
    expect(rowsUnder(page, 'Requested, not started')).toHaveLength(2)
  })

  /**
   * Every pull request the fixtures hold on the desk: the newest round of each, less the
   * ones that have left.
   *
   * **Written out rather than derived from the answer**, so that this holds the page against
   * the record and not against the rule it is testing. The four rounds of
   * `globex/portal#2350` are absent because that pull request merged, and `#2316` and
   * `#2372` appear once each although the fixtures hold two rounds of each — a row is one
   * pull request, which is DEV-957. `#421` is the one DEV-994 added, and before that change
   * it was the one with no row anywhere.
   *
   * **`#104` is DEV-996's, and it is on this list although the record holds no review of
   * it.** That is the point of it: a review GitHub asked for, recorded before any round
   * exists, which no query of reviews could reach. The claim below is about what the page
   * draws, and a request is a row the page draws — so leaving it out would make the
   * length assertion refuse the very row this change adds.
   */
  const ON_THE_DESK = [
    '#412',
    '#407',
    '#88',
    '#398',
    '#409',
    '#93',
    '#514',
    '#403',
    '#2316',
    '#2372',
    '#421',
    '#104',
  ]

  it('every pull request in play and not dismissed is drawn exactly once', async () => {
    /*
     * **The ticket's fourth acceptance criterion, over the rendered page.** The fixtures
     * hold a pull request in the shape of every group, so this is the invariant the group
     * exists to make true: a pull request on the desk and not dismissed is drawn once —
     * never twice, which is DEV-876's rule, and never nought, which is the silence DEV-994
     * removes.
     *
     * **Over the page and not over the answer**, because *drawn* is the page's word: the
     * arrays overlap on purpose, and `#403` and `#398` are each in two of them. Which group
     * a row goes in is this page's decision, so this is where the claim can be made at all.
     */
    const page = await shown(Inbox)

    /*
     * **Every row the page draws about a review.** "Your pull requests" is left out of
     * *this* tally deliberately: those are pull requests nobody has reviewed, which Review
     * Desk has no record of and the ticket puts out of scope — they are not on the desk
     * and the count below is not about them.
     *
     * **It is not left out of the claim, and since DEV-996 it cannot be.** The argument
     * that kept it out entirely was that every row above is a review and that group holds
     * pull requests nobody has reviewed, so the two could not name the same pull request.
     * A request is not a review. The assertion after the loop is where that half lives.
     */
    const drawn = [
      ...rowsUnder(page, 'Waiting on you'),
      ...rowsUnder(page, 'With the agent'),
      ...rowsUnder(page, 'Requested, not started'),
      ...rowsUnder(page, 'Waiting on the author'),
    ].map(row => row.text())

    for (const pr of ON_THE_DESK) {
      /*
       * The number, not followed by another digit: a row names it with no space after it
       * ("#88Cache the permissions lookup") and again inside its links, so a plain
       * `includes` of `#88` would also match `#884` and a padded one matches neither.
       */
      const names = new RegExp(`${pr}(?![0-9])`)
      const rows = drawn.filter(text => names.test(text))
      expect(rows, `${pr} is in play and not dismissed, so it is drawn once`)
        .toHaveLength(1)
    }
    /*
     * **And the page draws no row this list does not name**, which is the other direction
     * and the one a complement group can get wrong: without it a server drawing a merged
     * pull request as "Requested, not started" would pass every line above.
     */
    expect(drawn, 'one row per pull request on the desk, and no others')
      .toHaveLength(ON_THE_DESK.length)

    /*
     * **And nothing the page draws is also one of the developer's own pull requests.** The
     * fixtures hold `#415` and `#91` there, and a review request recorded against either
     * would draw the pull request twice — once under each heading — because
     * `own_prs_without_reviewer` is the one array the group's subtraction could forget. It
     * is asserted here rather than only in the test below it because this is where a
     * reader comes to find out what "exactly once" covers.
     */
    const ownPrs = rowsUnder(page, 'Your own').map(row => row.text())
    expect(ownPrs.length, 'the fixtures hold some, or this assertion is vacuous')
      .toBeGreaterThan(0)
    for (const pr of ['#415', '#91']) {
      const names = new RegExp(`${pr}(?![0-9])`)
      expect(
        drawn.filter(text => names.test(text)),
        `${pr} is the developer's own pull request and is drawn under that heading only`,
      ).toHaveLength(0)
    }
  })

  it('draws no second row for a pull request of the developer’s own', async () => {
    /*
     * **The one array the group's subtraction could forget, and the only backend that can
     * show it.** `own_prs_without_reviewer` holds pull requests nobody has reviewed, so
     * DEV-994 left it out of the subtraction with an argument: every candidate for the
     * group was a review, and the two sets could not meet. DEV-996 put a row in the group
     * that is not a review, and nothing stops a request being recorded against a pull
     * request that array holds — `#415` is in it. The server's own term for this
     * subtracts nothing, because `own_prs_without_reviewer` is empty there; this backend
     * is the only place the fault is reachable. Found by an independent review of this
     * change, which reproduced it exactly this way.
     */
    await resetDesk({
      review_requests: [
        { repo: 'acme/portal', pr: 415, requested_at: '2026-10-14T08:00:00Z', withdrawn_at: null },
      ],
    })
    const page = await shown(Inbox)

    const rows = [
      ...rowsUnder(page, 'Requested, not started'),
      ...rowsUnder(page, 'Your own'),
    ].filter(row => /#415(?![0-9])/.test(row.text()))
    expect(rows, 'one pull request, one row, whichever heading it belongs under')
      .toHaveLength(1)
    expect(rows[0]!.text()).toContain('No reviewer requested')
  })

  it('draws nothing for a pull request whose newest round is dismissed', async () => {
    /*
     * **The one place the invariant stops, and it stops on purpose.** A dismissal is the
     * developer saying they will not act on this round, so a group that put the pull
     * request back in front of them under another heading would undo their own act.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map(detail =>
        detail.review.id === UNSTARTED
          ? {
              ...detail,
              review: {
                ...detail.review,
                dismissed_at: '2026-10-14T09:00:00Z',
                dismissed_reason: 'the author withdrew the change',
              },
            }
          : detail) as typeof source.reviews,
    })
    const page = await shown(Inbox)

    /*
     * One row left, and it is the other kind: `#104`, the review GitHub asked for. The
     * assertion is on the pull request rather than on an empty group, because since
     * DEV-996 an empty group would also be what a backend that had stopped drawing
     * requests looked like.
     */
    expect(rowsUnder(page, 'Requested, not started')).toHaveLength(1)
    expect(page.text(), 'and nowhere else either').not.toContain('#421')
  })

  it('draws nothing for a pull request that is out of play', async () => {
    /*
     * **DEV-962's third way off the desk, which this backend did not ask about.** A pull
     * request converted to a draft, or whose review request was withdrawn, is paused and
     * comes back. It hid nothing while every group was a positive predicate — a missing
     * exclusion only ever kept a row *in* — and this group is a complement, so the same
     * omission would have drawn every out-of-play pull request as "Requested, not started".
     * Found by a red-team pass over this change's design, before the group existed.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map(detail =>
        detail.review.id === UNSTARTED
          ? {
              ...detail,
              review: {
                ...detail.review,
                out_of_play: 'draft' as const,
                out_of_play_at: '2026-10-14T09:00:00Z',
              },
            }
          : detail) as typeof source.reviews,
    })
    const page = await shown(Inbox)

    expect(rowsUnder(page, 'Requested, not started')).toHaveLength(1)
    expect(page.text()).not.toContain('#421')
  })

  it('does not tell the developer nothing touched a draft they just approved', async () => {
    /*
     * **The group's most reachable member, and the row must not lie to them about it.**
     * Approving a draft writes step 6 `done`, so the round has no running layer, a status
     * that is not `ready` and nothing posted — it arrives in this group one click after the
     * developer's own act. The row said "nothing has picked it up", which was false of a
     * review they had just signed off; it says no session is *working* on it, which is true
     * of every member. Found by a review of this change.
     */
    /*
     * `#407`'s draft, which the fixtures hold at `ready` and under "Needs you", moved to
     * where `approve_draft` leaves it: the status `approved`, step 6 `done`, and nothing
     * posted. **The real shape, not a review with no draft at all** — the first version of
     * this test emptied `drafts`, which put the row in the group for the ordinary reason
     * and asserted the wording against a premise it had not built.
     */
    const APPROVED = 15
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map(detail =>
        detail.review.id === APPROVED
          ? {
              ...detail,
              draft_status: 'approved' as const,
              layers: detail.layers.map(layer =>
                layer.number === 6
                  ? {
                      ...layer,
                      state: 'done' as const,
                      detail: 'approved by you',
                      updated_at: '2026-10-14T09:00:00Z',
                    }
                  : layer),
            }
          : detail) as typeof source.reviews,
      drafts: source.drafts.map(detail =>
        detail.draft.review_id === APPROVED
          ? {
              ...detail,
              draft: {
                ...detail.draft,
                status: 'approved' as const,
                event: 'comment' as const,
                approved_at: '2026-10-14T09:00:00Z',
              },
            }
          : detail) as typeof source.drafts,
    })
    const page = await shown(Inbox)

    expect(
      rowsUnder(page, 'Waiting on you').filter(row => row.text().includes('#407')),
      'an approved draft is waiting on nobody, so it leaves Needs you',
    ).toHaveLength(0)

    const drawn = rowsUnder(page, 'Requested, not started')
      .filter(row => row.text().includes('#407'))
    expect(drawn, 'and arrives here, because no session is posting it').toHaveLength(1)
    expect(drawn[0]!.text()).toContain('no session is working on it')
    expect(drawn[0]!.text(), 'a review they have just signed off has been touched')
      .not.toContain('nothing has picked it up')
  })

  it('leaves the group as soon as a layer is running', async () => {
    /*
     * The ticket's third acceptance criterion. **Level-triggered on the record rather than
     * on a dispatch**, which is what makes the group recover on its own: nothing tells
     * Review Desk that a session started, and the first thing a session writes takes the row
     * away.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.map(detail =>
        detail.review.id === UNSTARTED
          ? {
              ...detail,
              review: { ...detail.review, session_id: 'ses_dev994' },
              layers: detail.layers.map(layer =>
                layer.number === 4
                  ? {
                      ...layer,
                      state: 'running' as const,
                      detail: 'mapping the solution',
                      updated_at: '2026-10-14T09:00:00Z',
                      runs: [{
                        state: 'running' as const,
                        started_at: '2026-10-14T09:00:00Z',
                        ended_as: null,
                        finished_at: null,
                        seconds: null,
                        detail: 'mapping the solution',
                      }],
                    }
                  : layer),
            }
          : detail) as typeof source.reviews,
    })
    const page = await shown(Inbox)

    const left = rowsUnder(page, 'Requested, not started')
    expect(left.filter(row => row.text().includes('#421')), 'the round has left the group')
      .toHaveLength(0)
    const agent = rowsUnder(page, 'With the agent').filter(row => row.text().includes('#421'))
    expect(agent, 'drawn there instead, which is the whole of exactly one group')
      .toHaveLength(1)
  })

  it('is not a fresh database when it is the only thing on the desk', async () => {
    /*
     * **The bug the posted group's own comment records, a second time.** `totals.items` is
     * the groups that ask the developer for something and this group is deliberately not
     * among them — so a desk whose only pull request is one nobody has picked up has
     * `items` nought, nothing in progress and nothing posted, and `isEmpty` sent it to the
     * card reading "This database holds no reviews" over the thing the developer came to
     * find. Caught by a red-team pass over this change's design rather than by the page.
     */
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.filter(detail => detail.review.id === UNSTARTED),
      drafts: [],
      rules: [],
      own_prs: [],
    })
    const page = await shown(Inbox)

    expect(page.text()).not.toContain('Nothing here yet')
    expect(page.text()).toContain('Requested, not started')
    expect(page.text()).toContain('#421')
    /*
     * And the sentence above the group stops promising that a session produces what turns
     * up here, which it would be saying directly over a round no session has produced
     * anything for.
     */
    expect(page.text()).toContain('Nothing needs you')
    expect(page.text()).not.toContain('Anything a session produces turns up here')
  })

  it('holds DEV-990’s three-round shape, which no other group reaches', async () => {
    /*
     * **The ticket's first acceptance criterion, in the backend that is a second
     * implementation of the rule.** Round 1 posts and the author replies; round 2 opens
     * after the reply and posts, so DEV-990 reads round 2's session as having answered it;
     * the author pushes, so round 3 opens with nothing written to it. Round 1's reply is
     * answered, round 2 is not the newest round, and round 3 is in no array of its own — so
     * the pull request was in no group on the queue and recovered only if a session started.
     *
     * Built from `globex/portal#2372`, whose rounds 1 and 2 the fixtures already hold: the
     * second is posted and a third is opened after it.
     */
    const source = loadSource()
    const roundTwo = source.reviews.find(detail => detail.review.id === 63)!
    /*
     * Round 3 is the fixtures' own untouched round, re-identified onto this pull request:
     * no brief, no draft, no finding, no outcome and every step pending, which is what "has
     * been opened and not written to" is.
     */
    const untouched = source.reviews.find(detail => detail.review.id === UNSTARTED)!
    const roundThree = {
      ...untouched,
      review: {
        ...untouched.review,
        id: 71,
        repo: 'globex/portal',
        pr: 2372,
        round: 3,
        head_sha: 'e5f6a75',
        title: roundTwo.review.title,
        ticket_id: roundTwo.review.ticket_id,
        ticket_url: roundTwo.review.ticket_url,
        created_at: '2026-10-14T06:00:00Z',
      },
      nit_ticket: { ...untouched.nit_ticket, review_id: 71 },
    }
    await resetDesk({
      reviews: [
        ...source.reviews.map(detail =>
          detail.review.id === 63
            ? {
                ...detail,
                review: { ...detail.review, github_review_id: 'PRR_globex2372r2' },
              }
            : detail),
        roundThree,
      ] as typeof source.reviews,
      drafts: source.drafts.map(detail =>
        detail.draft.review_id === roundTwo.review.id
          ? {
              ...detail,
              draft: {
                ...detail.draft,
                status: 'posted' as const,
                event: 'comment' as const,
                posted_at: '2026-10-13T05:00:00Z',
              },
            }
          : detail) as typeof source.drafts,
    })
    const page = await shown(Inbox)

    const needing = rowsUnder(page, 'Waiting on you').filter(row => row.text().includes('#2372'))
    expect(needing, 'round 1’s reply is answered by round 2, which is DEV-990')
      .toHaveLength(0)
    const author = rowsUnder(page, 'Waiting on the author')
      .filter(row => row.text().includes('#2372'))
    expect(author, 'and round 2 is not the newest round').toHaveLength(0)

    const drawn = rowsUnder(page, 'Requested, not started')
      .filter(row => row.text().includes('#2372'))
    expect(drawn, 'so the pull request is here, in the group it used to fall out of')
      .toHaveLength(1)
    expect(drawn[0]!.text()).toContain('round 3')
    expect(drawn[0]!.find('.row').attributes('href')).toBe('/reviews/71')
  })
})

/*
 * **The one list, DEV-1325.** Queue and Reviews became Pull requests: tabs over one table, a
 * preview of the selected row, and J, K and Enter. The queue's own rules are tested above,
 * unchanged; these are the rules the one list adds.
 */
describe('the Pull requests list', () => {
  /*
   * **The clock, pinned two days after `globex/portal#2350` merged** (11 October 2026), so
   * *Done this week* holds a row. Against the real clock it is empty, and the *Done* half of
   * the membership test compared two empty lists — the self-review's round-1 F3. Only `Date`
   * is faked: `settle` runs on real timers.
   */
  beforeEach(async () => {
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(new Date('2026-10-13T12:00:00Z'))
    await resetDesk()
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  /** The pull request numbers one tab's panel draws, in order. */
  function panelNumbers(page: VueWrapper, view: string): string[] {
    return page.findAll(`#panel-${view} .queue-line .pr`).map(one => one.text().replace('#', ''))
  }

  /** The pull request numbers one of the sidebar's groups draws. */
  function sidebarNumbers(page: VueWrapper, group: string): string[] {
    return page.findAll(`#sidebar .group--${group} .side-row`)
      .map(one => one.text().match(/#(\d+)/)?.[1] ?? '')
  }

  it('holds exactly the sidebar’s rows under each of the sidebar’s groups', async () => {
    /*
     * **Contract 1 of DEV-1322's plan: the two never disagree.** The list keeps the queue's
     * merge and the sidebar has its own, so this compares what each draws — the same pull
     * requests, group for group, whatever order each sorts them in.
     */
    const layout = await shown(Layout)
    const page = await shown(Inbox)
    for (const [view, group] of [
      ['waiting', 'waiting_on_you'],
      ['reviewing', 'being_reviewed'],
      ['author', 'waiting_on_author'],
      ['done', 'done'],
    ] as const) {
      expect(panelNumbers(page, view).sort(), `${view} against the sidebar's ${group}`)
        .toEqual(sidebarNumbers(layout, group).sort())
    }
    expect(panelNumbers(page, 'waiting').length).toBeGreaterThan(0)
    expect(panelNumbers(page, 'done'), 'a Done row, so this half compares something').toContain('2350')
  })

  it('draws S17, not the empty-database card, on a desk whose only review finished this week', async () => {
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.filter(detail => detail.review.pr === 2350),
      drafts: [],
      rules: [],
      own_prs: [],
      review_requests: [],
    })
    const page = await shown(Inbox)
    expect(page.text()).not.toContain('Nothing here yet')
    const lines = page.findAll('[data-testid="nothing-needs-you"] .nothing-group').map(one => one.text())
    expect(lines[3]).toContain('Done this week · 1')
    expect(lines[3]).toContain('1 merged')
    expect(tabCount(page, 'Done')).toBe(1)
  })

  it('selects the row the pointer is over at once, and draws its header on that tick', async () => {
    /*
     * DEV-1374: the selection used to wait 120ms for the pointer to rest. Now the highlight
     * and the row's own number and title follow it with no timer — one tick, not a timeout.
     */
    const page = await shown(Inbox)
    const rows = page.findAll('#panel-waiting .queue-line')
    const number = rows[1]!.find('.pr').text()

    pointerComesFrom(300, 200)
    await rows[1]!.find('.row').trigger('mouseover', { clientX: 300, clientY: 400 })
    await page.vm.$nextTick()
    expect(page.find('#panel-waiting .queue-line--selected .pr').text()).toBe(number)
    expect(page.find('[data-testid="list-preview"]').text()).toContain(number)
  })

  it('keeps the row the pointer last crossed when it leaves the list, and swaps nothing later', async () => {
    /*
     * Self-review round 2: a timer outlived the pointer, and the preview swapped to a crossed
     * row under the click. No timer swaps the preview now; leaving only ends the wait.
     */
    const page = await shown(Inbox)
    const rows = page.findAll('#panel-waiting .queue-line')
    const selected = () => page.find('#panel-waiting .queue-line--selected .pr').text()

    pointerComesFrom(300, 200)
    await rows[1]!.find('.row').trigger('mouseover', { clientX: 300, clientY: 400 })
    await page.find('.list').trigger('mouseleave')
    const drawn = page.find('[data-testid="list-preview"] .number').text()
    await new Promise(resolve => setTimeout(resolve, 200))
    await settle(page)
    expect(selected()).toBe(rows[1]!.find('.pr').text())
    expect(page.find('[data-testid="list-preview"] .number').text(), 'nothing swapped after leaving')
      .toBe(drawn)
  })

  it('leaves a modified arrow to the browser', async () => {
    const page = await shown(Inbox)
    const push = vi.spyOn(page.vm.$router, 'push').mockResolvedValue(undefined)
    await page.find('#tab-waiting').trigger('keydown', { key: 'ArrowLeft', altKey: true })
    expect(push).not.toHaveBeenCalled()
    push.mockRestore()
  })

  it('opens the next tab with the arrow keys, and the first and last with Home and End', async () => {
    const page = await shown(Inbox)
    const push = vi.spyOn(page.vm.$router, 'push').mockResolvedValue(undefined)
    await page.find('#tab-waiting').trigger('keydown', { key: 'ArrowRight' })
    expect(push).toHaveBeenLastCalledWith({ query: { view: 'reviewing' } })
    await page.find('#tab-waiting').trigger('keydown', { key: 'ArrowLeft' })
    expect(push).toHaveBeenLastCalledWith({ query: { view: 'every' } })
    await page.find('#tab-waiting').trigger('keydown', { key: 'End' })
    expect(push).toHaveBeenLastCalledWith({ query: { view: 'every' } })
    push.mockRestore()
  })

  it('draws each row’s state word from stateWord, the sidebar’s word for it', async () => {
    const page = await shown(Inbox)
    const four12 = page.findAll('#panel-waiting .queue-line').find(one => one.text().includes('#412'))!
    expect(four12.find('.what-title').text()).toBe(stateWord('brief_ready'))
  })

  it('opens every row at its review’s Overview', async () => {
    const page = await shown(Inbox)
    const rows = page.findAll('#panel-waiting .queue-line')
    expect(rows.length).toBeGreaterThan(0)
    for (const one of rows) {
      const id = Number(one.find('.row').attributes('href')!.split('/').pop())
      expect(one.find('.row').attributes('href')).toBe(tabPath(id, 'overview'))
    }
  })

  it('selects the first row and previews it from the record, with the header’s next action', async () => {
    const page = await shown(Inbox)
    await settle(page)
    const first = page.find('#panel-waiting .queue-line')
    expect(first.classes()).toContain('queue-line--selected')

    const preview = page.find('[data-testid="list-preview"]')
    expect(preview.exists()).toBe(true)
    const number = first.find('.pr').text()
    expect(preview.text()).toContain(number)
    /* The state word is the row's own, and the action is `primaryAction`'s or none. */
    expect(preview.find('[data-testid="preview-state"]').text())
      .toBe(first.find('.what-title').text())
    const action = preview.find('[data-testid="preview-action"]')
    if (action.exists()) {
      expect(['Confirm the brief', 'Sign off and post']).toContain(action.text().replace('→', '').trim())
    }
  })

  it('draws the bottom line from bottomLine, and nothing when the brief has earned nothing', async () => {
    const page = await shown(Inbox)
    const rows = page.findAll('#panel-waiting .queue-line')
    for (const one of rows) {
      /* Focus selects at once; a pointer waits for a rest (review F6). */
      await one.find('.row').trigger('focusin')
      await settle(page)
      const id = Number(one.find('.row').attributes('href')!.split('/').pop())
      const brief = loadSource().reviews.find(detail => detail.review.id === id)?.brief
      const line = bottomLine(brief)
      const drawn = page.find('[data-testid="bottom-line"]')
      expect(drawn.exists(), `#${id}'s bottom line`).toBe(line != null)
      if (line?.headline) expect(drawn.text()).toContain(line.headline)
      for (const fact of line?.facts ?? []) expect(drawn.text()).toContain(fact.says)
    }
  })

  it('moves the selection with J and K, and not while the find field has the cursor', async () => {
    const page = await shown(Inbox, { attachTo: document.body })
    const keys = (key: string, target: EventTarget = window) =>
      target.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }))
    const selectedNumber = () => page.find('#panel-waiting .queue-line--selected .pr').text()

    const numbers = panelNumbers(page, 'waiting').map(pr => `#${pr}`)
    expect(selectedNumber()).toBe(numbers[0])
    keys('j')
    await settle(page)
    expect(selectedNumber()).toBe(numbers[1])
    keys('k')
    await settle(page)
    expect(selectedNumber()).toBe(numbers[0])

    /* Typed into the field, J is a letter. */
    keys('j', page.find('input#start').element)
    await settle(page)
    expect(selectedNumber()).toBe(numbers[0])
    page.unmount()
  })

  it('opens the selected row’s Overview with Enter', async () => {
    const page = await shown(Inbox, { attachTo: document.body })
    const href = page.find('#panel-waiting .queue-line--selected .row').attributes('href')
    /*
     * **Stubbed, not only watched.** A spy that lets the navigation run loads the review page
     * under the test, and on Linux CI that outran the 5-second timeout (the ready PR's first
     * run). What this test owns is that Enter asks the router for the Overview; the browser
     * test in `queue-rounds.spec.ts` owns arriving there.
     */
    const push = vi.spyOn(page.vm.$router, 'push').mockResolvedValue(undefined)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    await flushPromises()
    expect(push).toHaveBeenCalledWith(href)
    push.mockRestore()
    page.unmount()
  })

  it('narrows every tab to what the find field matches, and a link narrows nothing', async () => {
    const page = await shown(Inbox)
    const all = page.findAll('.queue-line').length
    await page.find('input#start').setValue('#412')
    await settle(page)
    expect(page.findAll('.queue-line').map(one => one.find('.pr').text())).toEqual(['#412'])

    await page.find('input#start').setValue('https://github.com/acme/portal/pull/1')
    await settle(page)
    expect(page.findAll('.queue-line')).toHaveLength(all)
  })

  it('draws Every review, not the empty-database card, on a desk whose inbox is empty', async () => {
    /*
     * **Found by the end-to-end run on an empty database.** The card is for an inbox with
     * nothing in it; *Every review* reads `GET /reviews`, which can still hold a dismissed
     * or finished review — so `/reviews`, which redirects here, must never land on the card.
     */
    const source = loadSource()
    const dismissed = source.reviews.map(detail => ({
      ...detail,
      review: { ...detail.review, dismissed_at: '2026-11-01T00:00:00Z', dismissed_reason: 'gone' },
    }))
    await resetDesk({ reviews: dismissed, drafts: [], rules: [], own_prs: [], review_requests: [] })
    const card = await shown(Inbox)
    expect(card.text()).toContain('Nothing here yet')
    expect(card.text(), 'no claim the inbox cannot make').not.toContain('This database holds no reviews')
    expect(card.find('a[href="/?view=every"]').exists()).toBe(true)

    const page = await shown(Inbox, { route: '/?view=every' })
    expect(page.text()).not.toContain('Nothing here yet')
    expect(page.find('#panel-every').exists()).toBe(true)
  })

  it('says Nothing needs you, with a line for every other group, when nothing waits', async () => {
    const source = loadSource()
    await resetDesk({
      reviews: source.reviews.filter(detail => detail.review.id === 70),
      drafts: [],
      rules: [],
      own_prs: [],
    })
    const page = await shown(Inbox)
    const card = page.find('[data-testid="nothing-needs-you"]')
    expect(card.exists()).toBe(true)
    const lines = card.findAll('.nothing-group').map(one => one.text())
    expect(lines.map(line => line.split(' · ')[0])).toEqual([
      'Being reviewed',
      'Waiting on the author',
      'Your own',
      'Done this week',
    ])
    expect(lines[0]).toContain('#421')
    /* And the preview says what changed since yesterday, from recorded times only. */
    expect(page.find('[data-testid="since-yesterday"]').exists()).toBe(true)
  })
})
