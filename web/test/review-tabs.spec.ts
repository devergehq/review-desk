import { describe, expect, it } from 'vitest'

import {
  REVIEW_TABS,
  findingAsked,
  findingPath,
  findingsCount,
  openWait,
  leadsToASignOff,
  primaryAction,
  retiredRouteTarget,
  tabPath,
} from '../app/utils/reviewTabs'
import { listCounts } from '../app/utils/findings'
import { repliesToAnswer } from '../app/utils/outcomes'
import type { ReviewState } from '../app/utils/stateWord'
import type { Outcome } from '../app/types/desk'

/*
 * DEV-1324: a review is one header and five tabs, and the step routes redirect into them.
 * The rules the header draws are functions of values, so they are asserted here; the
 * header itself is asserted in `review-header.nuxt.spec.ts` and the redirects in the browser,
 * in `e2e/redirects.spec.ts`, where there is a router to redirect.
 */

describe('the five tabs', () => {
  it('are Overview, Understanding, Findings, Draft and Replies, in that order', () => {
    expect(REVIEW_TABS.map(one => one.label))
      .toEqual(['Overview', 'Understanding', 'Findings', 'Draft', 'Replies'])
  })

  it('put Overview at the review’s own address and the rest under it', () => {
    expect(REVIEW_TABS.map(one => tabPath(7, one.tab))).toEqual([
      '/reviews/7',
      '/reviews/7/understanding',
      '/reviews/7/findings',
      '/reviews/7/draft',
      '/reviews/7/replies',
    ])
  })

  /*
   * **The tab counts the *To post* list, as S4 draws it** — "Findings 12" over "To post · 12"
   * — through `listCounts`, the count the Findings page's own three lists read. DEV-1328.
   */
  it('count the findings to post, and draw no count before there are any', () => {
    const findings = [
      { disposition: 'in_draft' }, { disposition: 'in_draft' },
      { disposition: 'held_back' }, { disposition: 'suppressed' },
    ] as never
    expect(findingsCount({ findings })).toBe(2)
    expect(findingsCount({ findings })).toBe(listCounts(findings).post)
    expect(findingsCount({ findings: [{ disposition: 'held_back' }] as never }), 'all ticketed').toBe(0)
    expect(findingsCount({ findings: [] })).toBeNull()
  })
})

describe('the address of one finding', () => {
  it('is the Findings tab with the finding asked for', () => {
    expect(findingPath(7, 'F9')).toBe('/reviews/7/findings?finding=F9')
  })

  it('reads the query first, then the hash, and nothing else', () => {
    expect(findingAsked({ finding: 'F9' }, '')).toBe(9)
    expect(findingAsked({ finding: 'F9' }, '#F3')).toBe(9)
    expect(findingAsked({}, '#F3')).toBe(3)
    expect(findingAsked({ finding: ['F4', 'F5'] }, '')).toBe(4)
    expect(findingAsked({ finding: 'nine' }, '#F3'), 'a bad query falls back to the hash').toBe(3)
    for (const hash of ['', '#', '#F', '#F0', '#f9', '#F9x', '#what-was-built']) {
      expect(findingAsked({}, hash), hash).toBeNull()
    }
  })
})

describe('the step routes the tabs replaced', () => {
  it.each([
    ['understand', '/reviews/9/understanding', ''],
    ['alternatives', '/reviews/9/understanding', '#what-was-chosen'],
    ['solution', '/reviews/9/understanding', '#what-was-built'],
    ['code-review', '/reviews/9/findings', ''],
    ['what-happened', '/reviews/9/replies', ''],
  ] as const)('send %s to its tab, at its band when it has one', (route, path, hash) => {
    expect(retiredRouteTarget('9', route, '')).toEqual({ path, hash, query: {} })
  })

  it('keep a fragment the link carried, over the band', () => {
    expect(retiredRouteTarget('9', 'code-review', '#F9').hash).toBe('#F9')
    expect(retiredRouteTarget('9', 'alternatives', '#what-was-built').hash).toBe('#what-was-built')
  })

  it('keep the query', () => {
    expect(retiredRouteTarget('9', 'code-review', '', { round: '2' }).query).toEqual({ round: '2' })
  })
})

describe('the open wait', () => {
  const now = new Date('2026-11-21T12:00:00Z')

  it('runs from when the draft became ready', () => {
    expect(openWait('draft_ready', { draft_ready_at: '2026-11-21T09:00:00Z' }, now)).toBe('3 hr')
  })

  it('is nothing for a state the record holds no start for', () => {
    for (const state of ['brief_ready', 'replies_in', 'posted'] as const) {
      expect(openWait(state, { draft_ready_at: '2026-11-21T09:00:00Z' }, now), state).toBeNull()
    }
  })

  it('is nothing when the draft’s ready time was not recorded', () => {
    expect(openWait('draft_ready', { draft_ready_at: null }, now)).toBeNull()
    expect(openWait('draft_ready', null, now)).toBeNull()
  })
})

describe('the one next action', () => {
  it('names the brief, and goes to Understanding, while the brief waits', () => {
    expect(primaryAction(5, 'brief_ready', []))
      .toEqual({ label: 'Confirm the brief', to: '/reviews/5/understanding' })
  })

  /* The contract DEV-1329 builds on: the draft-ready action is the sign-off. */
  it('is Sign off and post, on Draft, while the draft waits', () => {
    expect(primaryAction(5, 'draft_ready', []))
      .toEqual({
        label: 'Sign off and post',
        to: '/reviews/5/draft',
        note: 'An agent posts it under your name, with no bot banner, and does not ask you again.',
        under: 'An agent may post it as soon as you sign off.',
      })
  })

  /*
   * DEV-1329, S16: a later round names itself, and the note names the commit the round
   * read, because a sign-off is withdrawn when the head moves past it (DEV-962).
   */
  it('names a later round, and the commit it read, in the sign-off', () => {
    const action = primaryAction(5, 'draft_ready', [], { round: 2, head: '3c1e2a9f00' })
    expect(action?.label).toBe('Sign off round 2 and post')
    expect(action?.note).toBe('An agent posts round 2 under your name, with no bot banner, and does not ask you again. '
      + 'If the head moves past 3c1e2a9 before it is posted, the sign-off is withdrawn and nothing posts.')
    expect(action?.under).toBe('An agent may post round 2 as soon as you sign off.')
    expect(primaryAction(5, 'draft_ready', [], { round: 1, head: '7f3c2d1' })?.label)
      .toBe('Sign off and post')
  })

  /* A round with no head recorded names no commit, rather than naming nothing. */
  it('leaves the commit out of the note when the round recorded none', () => {
    expect(primaryAction(5, 'draft_ready', [], { round: 3, head: null })?.note)
      .toBe('An agent posts round 3 under your name, with no bot banner, and does not ask you again.')
  })

  /*
   * DEV-1330: a reply is answered on Replies — one reply's action selects it there, not on
   * Findings, which refuses every decision on the posted review a reply arrives on.
   */
  it('opens the one reply to answer on Replies, or counts the replies and goes to Replies', () => {
    expect(primaryAction(5, 'replies_in', ['F3']))
      .toEqual({ label: 'Answer F3', to: '/reviews/5/replies?finding=F3' })
    expect(primaryAction(5, 'replies_in', ['F3', 'F9']))
      .toEqual({ label: 'Answer 2 replies', to: '/reviews/5/replies' })
  })

  it('is nothing at all for a review with nothing for the developer to do', () => {
    const nothing: ReviewState[] = [
      'not_started', 'being_written', 'waiting_for_session', 'posted',
      'merged', 'closed', 'dismissed', 'out_of_play', 'superseded',
    ]
    for (const state of nothing) expect(primaryAction(5, state, ['F3']), state).toBeNull()
    expect(primaryAction(5, 'replies_in', []), 'replies with none to answer').toBeNull()
  })

  it('never says Continue', () => {
    const states: ReviewState[] = ['brief_ready', 'draft_ready', 'replies_in']
    for (const state of states) {
      expect(primaryAction(5, state, ['F1'])?.label).not.toMatch(/continue/i)
    }
  })
})

describe('the replies that wait on an answer', () => {
  let id = 0
  const outcome = (
    seq: number,
    kind: Outcome['kind'],
    actor: Outcome['actor'],
    at: string,
  ) => ({ id: (id += 1), finding_seq: seq, finding_key: `F${seq}`, kind, actor, occurred_at: at })

  it('are the findings whose newest outcome is the author replying', () => {
    expect(repliesToAnswer([
      outcome(3, 'replied', 'author', '2026-11-01T10:00:00Z'),
      outcome(1, 'replied', 'author', '2026-11-01T09:00:00Z'),
      outcome(2, 'kept', 'developer', '2026-11-01T09:00:00Z'),
    ])).toEqual(['F1', 'F3'])
  })

  it('stop waiting once something later is recorded on the finding', () => {
    expect(repliesToAnswer([
      outcome(4, 'replied', 'author', '2026-11-01T10:00:00Z'),
      outcome(4, 'raised_again', 'developer', '2026-11-02T10:00:00Z'),
      outcome(5, 'replied', 'author', '2026-11-01T10:00:00Z'),
      outcome(5, 'thread_resolved', 'harvester', '2026-11-03T10:00:00Z'),
    ])).toEqual([])
  })

  it('read the order an outcome was written in when two share a time', () => {
    expect(repliesToAnswer([
      outcome(6, 'code_changed_after', 'harvester', '2026-11-01T10:00:00Z'),
      outcome(6, 'replied', 'author', '2026-11-01T10:00:00Z'),
    ])).toEqual(['F6'])
  })

  it('are none when nothing came back', () => {
    expect(repliesToAnswer([])).toEqual([])
  })
})

describe('what a Mac without the right to sign off is not led to', () => {
  it('is every action but reading a reply', () => {
    const toRead = { answer: [], read: ['F3'] }
    expect(leadsToASignOff('brief_ready', toRead)).toBe(true)
    expect(leadsToASignOff('draft_ready', toRead)).toBe(true)
    expect(leadsToASignOff('replies_in', { answer: ['F3'], read: ['F3'] })).toBe(true)
    expect(leadsToASignOff('replies_in', toRead)).toBe(false)
  })
})
