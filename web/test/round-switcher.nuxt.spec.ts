// @vitest-environment nuxt
import { beforeAll, beforeEach, describe, expect, it } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { flushPromises, type VueWrapper } from '@vue/test-utils'

import { resetDesk } from '../app/composables/useReviewDesk'

import Understand from '../app/pages/reviews/[id]/understanding.vue'
import CodeReview from '../app/pages/reviews/[id]/findings.vue'
import Draft from '../app/pages/reviews/[id]/draft.vue'
import WhatHappened from '../app/pages/reviews/[id]/replies.vue'
import { LOAD_MS, loadDiagrams } from './load-diagrams'

beforeAll(loadDiagrams, LOAD_MS)

/*
 * **The round switcher, on every step page. DEV-976.**
 *
 * A review is one round of a pull request and that was a dead end: round 2 is a new record
 * and from inside it there was no way back to round 1. Patrick, 14 October 2026: "there's
 * no way for me to actually go back to the previous round… especially when I go and look at
 * the understand, the alternatives, the solution map, and even the code review. It's really
 * important to be able to see where we've come from, not just this specific point in time."
 *
 * ## It is mounted on all six pages rather than on the component
 *
 * The acceptance criterion is "**every** step page of a multi-round review shows the round
 * switcher", and that is a claim about the six pages, not about `RoundSwitcher`. A component
 * test would pass with the switcher wired into five of them. So each case here runs the
 * whole list, and a page added to `ReviewStepPage` later is one line from being covered.
 *
 * ## The fixtures are the ones `app/data/reviews.json` already holds
 *
 * No invented round is needed, because the sample records already carry three pull requests
 * with more than one round and the backend derives `rounds` from them — which is also what
 * makes this a test of the derivation and not of a literal:
 *
 * | Fixture | Rounds | What it is here for |
 * |---|---|---|
 * | `globex/portal#2350` | 4 (reviews 64–67) | round 1 posted, round 2 wrote the brief, round 4 unposted and newest |
 * | `globex/portal#2316` | 2 (reviews 60, 61) | round 2 points back at round 1 |
 * | `globex/portal#2372` | 2 (reviews 62, 63) | no round wrote a brief, so no page claims one did |
 * | `acme/portal#514` | 1 (review 41) | a single-round review draws no switcher at all |
 *
 * **What a jsdom test cannot check is the layout.** "It fits at 390 px with no horizontal
 * scroll" is computed geometry and would pass here against any stylesheet;
 * `e2e/rounds.spec.ts` measures it in a real browser. This file checks that the rule is
 * stated and the links are right; the browser checks that it holds.
 */

/** #2350 round 3: no brief of its own, and round 2 is the round that wrote one. */
const THIRD_OF_FOUR = 66
/** #2350 round 2: the round that wrote the brief. */
const SECOND_OF_FOUR = 65
/** #2350 round 1: posted, no brief, and nothing before it to point at. */
const FIRST_OF_FOUR = 64
/** #2350 round 4: the newest round, unposted — the one being worked on. */
const FOURTH_OF_FOUR = 67
/** #2316 round 2, whose round 1 wrote the brief. */
const SECOND_OF_TWO = 61
/** #2372 round 2, where no round of the pull request wrote a brief. */
const NEITHER_WROTE_ONE = 63
/** #514, the real-length review, and the only round of its pull request. */
const ONE_ROUND = 41

const STILL_READING = /Reading [^…]*…/

/** Let every pending read finish. The shape `screens.nuxt.spec.ts` argues for. */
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
 * The four tabs that draw a step's page, each with the suffix its route carries.
 *
 * **Four, since DEV-1324**: Understand, Alternatives and Solution were three addresses of
 * one page and are now one tab, Understanding, whose round switcher is Understand's.
 */
const PAGES = [
  { step: 'Understand', suffix: 'understanding', component: Understand },
  { step: 'Code review', suffix: 'findings', component: CodeReview },
  { step: 'Draft', suffix: 'draft', component: Draft },
  { step: 'What happened', suffix: 'replies', component: WhatHappened },
] as const

/** The tab the brief feeds, which is the one a later round can hold none of. */
const FROM_THE_BRIEF = PAGES.slice(0, 1)
/** The three whose record is the round's own, whatever any earlier round holds. */
const ITS_OWN = PAGES.slice(1)

async function shown(page: (typeof PAGES)[number], id: number) {
  const mounted = await mountSuspended(page.component, { route: `/reviews/${id}/${page.suffix}` })
  await settle(mounted)
  return mounted
}

/** The switcher on a page, or null where it drew none. */
function switcher(page: VueWrapper) {
  const found = page.find('nav.rounds')
  return found.exists() ? found : null
}

/** Every round the switcher drew, as its text and where it goes. */
function chips(page: VueWrapper) {
  return page.findAll('nav.rounds .round').map(one => ({
    text: one.text(),
    to: one.attributes('href') ?? null,
    current: one.attributes('aria-current') ?? null,
    tag: one.element.tagName,
  }))
}

beforeEach(async () => {
  await resetDesk()
})

describe('every step page of a multi-round review', () => {
  /** The acceptance criterion, run over the six pages rather than asserted of one. */
  it.each(PAGES)('$step: shows the round switcher, saying which round of how many', async (page) => {
    const mounted = await shown(page, THIRD_OF_FOUR)
    const found = switcher(mounted)
    expect(found, `${page.step} draws the switcher`).not.toBeNull()
    expect(found!.text(), `${page.step} says which round`).toContain('Round 3 of 4')
  })

  it('names the pull request’s rounds in its own landmark', async () => {
    const mounted = await shown(PAGES[0], THIRD_OF_FOUR)
    expect(switcher(mounted)!.attributes('aria-label'))
      .toBe('The rounds of this pull request')
  })

  /**
   * **Every link opens the same step of the linked round.** Keeping your place is the whole
   * request: a reader on Alternatives in round 3 wants Alternatives in round 1.
   */
  it.each(PAGES)('$step: links each other round to that round’s copy of this same step', async (page) => {
    const mounted = await shown(page, THIRD_OF_FOUR)
    expect(chips(mounted).map(one => one.to), `${page.step}`).toEqual([
      `/reviews/${FIRST_OF_FOUR}/${page.suffix}`,
      `/reviews/${SECOND_OF_FOUR}/${page.suffix}`,
      null,
      `/reviews/${FOURTH_OF_FOUR}/${page.suffix}`,
    ])
  })

  /** A link to the page you are on does nothing, and a keyboard user cannot tell. */
  it.each(PAGES)('$step: draws the round being read as text, marked as the page you are on', async (page) => {
    const here = chips(await shown(page, THIRD_OF_FOUR))[2]!
    expect(here.tag, `${page.step}`).toBe('SPAN')
    expect(here.current, `${page.step}`).toBe('page')
  })

  /**
   * **Keyboard reach is the browser's**, which is the reason there is no button and no
   * handler here: every round is an anchor or a span, so the tab order and the global
   * `:focus-visible` ring are what they already are everywhere else, and Back works.
   */
  it('reaches every other round with an anchor rather than a handler', async () => {
    const mounted = await shown(PAGES[0], THIRD_OF_FOUR)
    const anchors = mounted.findAll('nav.rounds a')
    expect(anchors).toHaveLength(3)
    expect(mounted.findAll('nav.rounds button')).toHaveLength(0)
    for (const anchor of anchors) expect(anchor.attributes('href')).toMatch(/^\/reviews\/\d+\//)
  })

  describe('what each round says about where it stands', () => {
    /*
     * **`#2350` merged**, which is why its newest unposted round reads "not posted" rather
     * than "being worked on": nothing is being worked on once the pull request is over, and
     * three rounds of this very pull request sitting in "drafts to approve" was DEV-957.
     * The open pull request's wording is asserted below.
     */
    it('gives the posted round its day, and the rest of a merged one no promise', async () => {
      const drawn = chips(await shown(PAGES[0], THIRD_OF_FOUR)).map(one => one.text)
      expect(drawn[0], 'round 1 posted').toContain('posted 9 October 2026')
      expect(drawn[1], 'round 2 was pushed past').toContain('not posted')
      expect(drawn[2], 'round 3 was pushed past').toContain('not posted')
      expect(drawn[3], 'round 4 of a merged pull request').toContain('not posted')
      expect(drawn.join(' '), 'and none of them claims to be in hand')
        .not.toContain('being worked on')
    })

    /** The newest unposted round of a pull request still open is the one in hand. */
    it('calls the newest unposted round of an open pull request the one in hand', async () => {
      const drawn = chips(await shown(PAGES[0], SECOND_OF_TWO)).map(one => one.text)
      expect(drawn).toHaveLength(2)
      expect(drawn[1]).toContain('being worked on')
    })

    it('carries each round’s head commit at seven characters', async () => {
      const drawn = chips(await shown(PAGES[0], THIRD_OF_FOUR)).map(one => one.text)
      expect(drawn[0]).toContain('e5f6a75')
      expect(drawn[1]).toContain('f6a7b86')
      expect(drawn[2]).toContain('a7b8c97')
      expect(drawn[3]).toContain('b8c9d08')
    })

    /*
     * No round of `#2350` is dismissed in the fixtures, so no chip carries the word. That a
     * dismissed one *does* is measured in a real browser — `e2e/rounds.spec.ts` dismisses a
     * round through the dashboard's own API, which is the only path to it — and the rule
     * behind it in `test/rounds.spec.ts`.
     */
    it('marks no round where none of them is dismissed', async () => {
      const mounted = await shown(PAGES[0], THIRD_OF_FOUR)
      expect(mounted.findAll('nav.rounds .tag')).toHaveLength(0)
    })
  })
})

describe('a review whose pull request has one round', () => {
  /** Every review is a round, so a timeline of one restates the page's own header. */
  /*
   * **A test for each page, here and above** (DEV-1689). This is the longest review there is,
   * and its pages in one test ran out of its five seconds on a slow machine. The test went on
   * opening them after it had failed, which moved the next test's page to this review too.
   */
  it.each(PAGES)('shows no switcher on $step', async (page) => {
    const mounted = await shown(page, ONE_ROUND)
    expect(switcher(mounted), `${page.step} draws none`).toBeNull()
    expect(mounted.text(), `${page.step} says no "of 1"`).not.toContain('Round 1 of 1')
  })
})

describe('where a step was written, when this round did not write it', () => {
  /**
   * **The acceptance criterion, and the measurement behind it.** Nothing carries a brief
   * between rounds: `briefs` is keyed by the review id, as is every record behind steps 1
   * to 4, and opening a round copies none of it. So the state the record has is "this round
   * wrote none and an earlier round did" — said in words, with a link to that round.
   *
   * Round 2 rather than round 1, which is the case the contract field exists for: round 1 of
   * `#2350` wrote no brief and round 2 did, so guessing the first round would be wrong here.
   */
  it('says so in the heading, and links to the round that wrote the last brief', async () => {
    for (const page of FROM_THE_BRIEF) {
      const mounted = await shown(page, THIRD_OF_FOUR)

      /*
       * **The heading is the answer, not an absence.** It used to read "Nothing has been
       * written about this problem yet" here, over a pull request holding a brief one round
       * back — which is the ambiguity the issue was raised to remove rather than a smaller
       * version of it. Asserted as the `h1` rather than as page text, because the whole
       * point is which sentence is read first.
       *
       * **And it claims a brief rather than a step**, which is all `brief_written` measures.
       * Review 65 is round 2 here and its brief holds `options: []`, so a heading reading
       * "Round 2 wrote this pull request's alternatives" sent the reader to a page saying
       * "None was recorded" — the ambiguity inverted. Found by a review of this branch.
       */
      expect(mounted.find('h2.headline').text(), `${page.step} heading`)
        .toBe('The last brief before this round was written in round 2.')
      expect(mounted.text(), `${page.step} says what this round wrote`)
        .toContain('Round 3 wrote none of its own, and nothing carries a brief from one '
          + 'round to the next.')

      /* The notice under it is a destination, and nothing the heading already said. */
      const link = mounted.findAll('a')
        .find(one => one.text().includes(`Open round 2’s ${page.step}`))
      expect(link, `${page.step} links to round 2`).toBeDefined()
      expect(link!.attributes('href')).toBe(`/reviews/${SECOND_OF_FOUR}/${page.suffix}`)
      expect(mounted.text(), `${page.step} does not say it twice`)
        .not.toContain('Nothing has been written')
    }
  })

  /** The round that wrote the brief has one of its own, so there is nothing to point at. */
  it('says nothing on the round that wrote the brief', async () => {
    for (const page of FROM_THE_BRIEF) {
      const mounted = await shown(page, SECOND_OF_FOUR)
      expect(mounted.text(), `${page.step}`).not.toContain('The last brief before this round')
    }
  })

  /** A first round has nothing before it, whatever it holds. */
  it('says nothing on a first round', async () => {
    for (const page of FROM_THE_BRIEF) {
      const mounted = await shown(page, FIRST_OF_FOUR)
      expect(mounted.text(), `${page.step}`).not.toContain('The last brief before this round')
    }
  })

  it('says nothing where no round of the pull request wrote one', async () => {
    for (const page of FROM_THE_BRIEF) {
      const mounted = await shown(page, NEITHER_WROTE_ONE)
      expect(mounted.text(), `${page.step}`).not.toContain('The last brief before this round')
    }
  })

  it('points a two-round pull request’s second round back at its first', async () => {
    const mounted = await shown(PAGES[0], SECOND_OF_TWO)
    expect(mounted.find('h2.headline').text())
      .toBe('The last brief before this round was written in round 1.')
    const link = mounted.findAll('a').find(one => one.text().includes('Open round 1’s Understand'))
    expect(link).toBeDefined()
    expect(link!.attributes('href')).toBe('/reviews/60/understanding')
  })

  /**
   * **Steps 5 to 7 never say they were written in another round.** A round's findings, its
   * draft and its harvest are its own, written against its own head commit; "written in
   * round 2" would be false about the one thing rounds exist to separate. Asserted on the
   * round that would otherwise say it, so the test fails if the allowlist widens.
   */
  it.each(ITS_OWN)('$step: never says a later step was written in another round', async (page) => {
    const mounted = await shown(page, THIRD_OF_FOUR)
    expect(switcher(mounted), `${page.step} still draws the switcher`).not.toBeNull()
    expect(mounted.text(), `${page.step}`).not.toContain('The last brief before this round')
    expect(mounted.text(), `${page.step}`).not.toContain('wrote the last one')
  })
})
