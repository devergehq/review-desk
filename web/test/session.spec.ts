import { describe, expect, it } from 'vitest'

import {
  deliveryLine,
  freshSessionLine,
  MESSAGES_CHECKED_WITHIN_SECONDS,
  sessionAnswered,
  sessionLine,
} from '../app/utils/session'
import type { ReviewMessage, ReviewSession, SessionReading, SessionStatus } from '../app/types/desk'

function reading(status: SessionStatus, over: Partial<SessionReading> = {}): SessionReading {
  return {
    status,
    allele_state: status === 'gone' ? 'done' : null,
    state_age_secs: 372,
    detail: null,
    read_at: '2026-10-30T11:05:12Z',
    ...over,
  }
}

describe('the session strip', () => {
  it('draws nothing when there was nobody to ask', () => {
    expect(sessionLine(null)).toBeNull()
    expect(sessionLine(undefined)).toBeNull()
  })

  it('says a session blocked on a prompt is waiting, for how long, and where to answer it', () => {
    expect(sessionLine(reading('awaiting_input'))).toEqual({
      tone: 'waiting',
      label: 'Waiting on a permission prompt',
      facts: '6 min · answer it in Allele',
    })
  })

  it('says how long a working session has been at it', () => {
    expect(sessionLine(reading('running'))?.facts).toBe('for 6 min')
  })

  it('tells a suspended session from a gone one', () => {
    expect(sessionLine(reading('gone', { allele_state: 'suspended' }))?.label)
      .toBe('Session not running')
    expect(sessionLine(reading('gone', { allele_state: 'done' }))?.label).toBe('Session gone')
    expect(sessionLine(reading('gone', { allele_state: null }))?.facts)
      .toContain('Allele has no session with this id')
  })

  it('says unknown and passes on what Allele said, rather than guessing', () => {
    const line = sessionLine(reading('unknown', { detail: 'Allele answered internal: it broke' }))
    expect(line?.label).toBe('Unknown')
    expect(line?.facts).toBe('Allele answered internal: it broke')
  })

  it('draws a strip for an Allele it cannot reach, so the silence is not mistaken for calm', () => {
    expect(sessionLine(reading('unreachable'))?.label).toBe('Can\'t reach Allele')
  })
})

describe('whether Allele has answered', () => {
  it.each([
    ['running', true],
    ['awaiting_input', true],
    ['finished', true],
    ['gone', true],
    ['unknown', false],
    ['unreachable', false],
  ] as const)('%s → %s', (status, answered) => {
    expect(sessionAnswered(reading(status))).toBe(answered)
  })

  it('is no answer when there is no Allele', () => {
    expect(sessionAnswered(null)).toBe(false)
  })
})

describe('whether a message has reached the session', () => {
  const asked: ReviewMessage = {
    review_id: 41,
    seq: 1,
    step: 'draft',
    author: 'developer',
    kind: 'ask',
    body: 'Why?',
    in_reply_to: null,
    created_at: '2026-10-30T11:00:00Z',
    read_at: null,
    read_by_session: null,
    handed_over_at: null,
    handed_over_count: 0,
    about: { tab: 'draft', finding: null },
    parsed: false,
    answer: null,
    superseded_by: null,
    suggestion_answers: [],
  }
  const now = new Date('2026-10-30T11:05:00Z')

  it('says who read it and when', () => {
    expect(deliveryLine(
      { ...asked, read_at: '2026-10-30T11:04:00Z', read_by_session: 'allele-1' },
      null,
      now,
    )).toBe('Read by allele-1 1 min ago')
  })

  /** A session read with its reading and the record's last check. DEV-1381. */
  function session(
    status: SessionStatus | null,
    checked: string | null,
  ): Pick<ReviewSession, 'reading' | 'messages_checked_at'> {
    return { reading: status ? reading(status) : null, messages_checked_at: checked }
  }

  it('says not delivered only where Allele gives a reason, whenever it last checked', () => {
    for (const checked of [null, '2026-10-30T11:04:20Z', '2026-10-30T10:00:00Z']) {
      expect(deliveryLine(asked, session('gone', checked), now))
        .toBe('Not delivered · the session is gone, so nothing will read it')
      expect(deliveryLine(asked, session('awaiting_input', checked), now))
        .toBe('Not delivered · the session is waiting on a permission prompt')
    }
  })

  it('says how long ago the session checked, while that is within the limit', () => {
    expect(deliveryLine(asked, session('running', '2026-10-30T11:04:20Z'), now))
      .toBe('Not read yet · the session last checked 40 sec ago')
    expect(deliveryLine(asked, session(null, '2026-10-30T11:05:00Z'), now))
      .toBe('Not read yet · the session last checked just now')
  })

  it('still calls fifteen minutes exactly a wait, not a stop', () => {
    const atTheLimit = new Date(now.getTime() - MESSAGES_CHECKED_WITHIN_SECONDS * 1000)
    expect(deliveryLine(asked, session('finished', atTheLimit.toISOString()), now))
      .toBe('Not read yet · the session last checked 15 min ago')
  })

  it('calls a second past the limit a stop, though the minute shown is still fifteen', () => {
    const past = new Date(now.getTime() - (MESSAGES_CHECKED_WITHIN_SECONDS + 1) * 1000)
    expect(deliveryLine(asked, session('finished', past.toISOString()), now))
      .toBe('Not read yet · the session hasn\'t checked for messages in 15 min, so its watcher may have stopped')
  })

  it('says the watcher may have stopped once the last check is past the limit', () => {
    expect(MESSAGES_CHECKED_WITHIN_SECONDS).toBe(900)
    expect(deliveryLine(asked, session('finished', '2026-10-30T10:47:00Z'), now))
      .toBe('Not read yet · the session hasn\'t checked for messages in 18 min, so its watcher may have stopped')
  })

  it('says so with Allele unreachable or absent too: the check is the record\'s', () => {
    expect(deliveryLine(asked, session('unreachable', '2026-10-30T10:47:00Z'), now))
      .toContain('so its watcher may have stopped')
    expect(deliveryLine(asked, session(null, '2026-10-30T10:47:00Z'), now))
      .toContain('so its watcher may have stopped')
  })

  it('says nothing has checked on a review never checked', () => {
    expect(deliveryLine(asked, session('running', null), now))
      .toBe('Not read yet · nothing has checked for messages on this review')
    expect(deliveryLine(asked, session(null, null), now))
      .toBe('Not read yet · nothing has checked for messages on this review')
  })

  it('claims nothing about a check before the session read has answered', () => {
    expect(deliveryLine(asked, null, now)).toBe('Not read yet')
    expect(deliveryLine(asked, undefined, now)).toBe('Not read yet')
  })

  it('says when Allele handed it to the session, once', () => {
    const once = { ...asked, handed_over_at: '2026-10-30T11:04:40Z', handed_over_count: 1 }
    expect(deliveryLine(once, session('running', '2026-10-30T11:04:50Z'), now))
      .toBe('Not read yet · handed to the session 20 sec ago')
    expect(deliveryLine(once, null, now))
      .toBe('Not read yet · handed to the session 20 sec ago')
  })

  it('says how many times, and when most recently, after the first', () => {
    const thrice = { ...asked, handed_over_at: '2026-10-30T11:01:00Z', handed_over_count: 3 }
    expect(deliveryLine(thrice, session('finished', '2026-10-30T11:04:50Z'), now))
      .toBe('Not read yet · handed to the session 3 times, most recently 4 min ago')
  })

  it('keeps gone and waiting on a permission prompt over a handover', () => {
    const once = { ...asked, handed_over_at: '2026-10-30T11:04:40Z', handed_over_count: 1 }
    expect(deliveryLine(once, session('gone', '2026-10-30T11:04:50Z'), now)).toContain('the session is gone')
    expect(deliveryLine(once, session('awaiting_input', '2026-10-30T11:04:50Z'), now)).toContain('permission prompt')
  })

  it('says the handover ahead of when the session last checked, however long ago', () => {
    const once = { ...asked, handed_over_at: '2026-10-30T11:04:40Z', handed_over_count: 1 }
    expect(deliveryLine(once, session('finished', '2026-10-30T10:30:00Z'), now))
      .toBe('Not read yet · handed to the session 20 sec ago')
    expect(deliveryLine(once, session('finished', null), now))
      .toBe('Not read yet · handed to the session 20 sec ago')
    expect(deliveryLine(asked, session('finished', null), now))
      .toBe('Not read yet · nothing has checked for messages on this review')
  })

  it('says read, not handed over, once the session has marked it read', () => {
    const read = {
      ...asked,
      handed_over_at: '2026-10-30T11:01:00Z',
      handed_over_count: 1,
      read_at: '2026-10-30T11:04:00Z',
      read_by_session: 'allele-1',
    }
    expect(deliveryLine(read, null, now)).toBe('Read by allele-1 1 min ago')
  })

  it('says nothing about a reply, which is read by being on the page', () => {
    expect(deliveryLine({ ...asked, author: 'session', kind: 'reply' }, null, now)).toBeNull()
  })
})

describe('a fresh session the developer asked for', () => {
  const now = new Date('2026-10-30T11:21:00Z')

  it('is nothing when nothing is asked', () => {
    expect(freshSessionLine(null, now)).toBeNull()
  })

  it('is waiting at first, and not picked up after two minutes', () => {
    const asked = { requested_at: '2026-10-30T11:20:30Z', declined_at: null, declined_reason: null }
    expect(freshSessionLine(asked, now)?.tone).toBe('waiting')
    expect(freshSessionLine({ ...asked, requested_at: '2026-10-30T11:10:00Z' }, now)?.tone)
      .toBe('late')
  })

  it('says why it was declined', () => {
    expect(freshSessionLine({
      requested_at: '2026-10-30T11:20:00Z',
      declined_at: '2026-10-30T11:20:40Z',
      declined_reason: 'still running',
    }, now)?.text).toBe('Not started · still running')
  })
})

describe('a session on another Mac', () => {
  const now = new Date('2026-10-30T11:05:00Z')
  const asked = {
    seq: 1,
    author: 'developer',
    kind: 'ask',
    read_at: null,
    handed_over_at: null,
    handed_over_count: 0,
  } as ReviewMessage
  const away = {
    reading: reading('unreachable'),
    messages_checked_at: null,
    session_mac: 'Laptop',
  }

  it('names the Mac that is away and never calls its session gone', () => {
    expect(sessionLine(away.reading, 'Laptop')).toEqual({
      tone: 'unreachable',
      label: 'Cannot reach Laptop',
      facts: 'the session may still be at work there',
    })
    expect(deliveryLine(asked, away, now)).toBe('Cannot reach Laptop. The question waits.')
  })

  it('says what is known of a question that was handed over before the Mac went away', () => {
    const handed = { ...asked, handed_over_count: 1, handed_over_at: '2026-10-30T11:04:00Z' }
    expect(deliveryLine(handed, away, now))
      .toBe('Not read yet · handed to the session 1 min ago')
  })

  it('says why a session there has ended', () => {
    const left = reading('gone', { allele_state: null, detail: 'Laptop is not joined any more' })
    expect(sessionLine(left, 'Laptop')?.facts)
      .toBe('Laptop is not joined any more · nothing will pick this review up')
    // On one Mac the words are as they were.
    expect(sessionLine(left)?.facts)
      .toBe('Allele has no session with this id · nothing will pick this review up')
    expect(sessionLine(reading('gone', { allele_state: 'archived' }), 'Laptop')?.facts)
      .toBe('archived in Allele · nothing will pick this review up')
  })
})
