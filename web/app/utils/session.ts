/*
 * What the strip under a review's trail says about its Allele session.
 *
 * Nothing here reads or writes a record, as nothing in `utils/` does. The reading comes
 * from `GET /reviews/{id}/session`, which is Allele's answer, not the record's — so every
 * sentence here says what Allele said, and says nothing when there was no one to ask.
 */

import type { FreshSessionState, ReviewMessage, ReviewSession, SessionReading } from '~/types/desk'

import { agoLabel, durationLabel, secondsSince } from './format'

/**
 * How often a review page asks again while it is visible.
 *
 * The same five seconds the draft page re-reads a signed-off review at, and for the same
 * reason: this reports on something the page does not control, so it should not add much
 * delay of its own. The server answers within about a second whatever Allele does.
 */
export const SESSION_READ_EVERY_SECONDS = 5

/** Which of the strip's looks a reading takes. */
export type SessionTone = 'working' | 'waiting' | 'finished' | 'gone' | 'unknown' | 'unreachable'

/** One line on the strip: the state in a few words, and the facts after it. */
export interface SessionLine {
  tone: SessionTone
  /** The state, which is the bold part. */
  label: string
  /** What follows it, or `null` when there is nothing to add. */
  facts: string | null
}

/**
 * The strip's line for a reading, or `null` when the page should draw no strip.
 *
 * **Null is no Allele or no session**, which is how every review looked before the strip
 * existed — absent is silent. Every other reading draws something, including the two that
 * are Allele's or the socket's fault, because "can't reach Allele" is useful and a strip
 * that vanished when Allele stopped would look like nothing was wrong.
 *
 * `mac` is the Mac the session is on, where the records are of several. **One that is away is
 * named, and its session is never called gone**: it may well be at work there.
 */
export function sessionLine(
  reading: SessionReading | null | undefined,
  mac?: string | null,
): SessionLine | null {
  if (reading == null) return null
  const age = durationLabel(reading.state_age_secs)

  switch (reading.status) {
    case 'running':
      return { tone: 'working', label: 'Working', facts: age ? `for ${age}` : null }
    case 'awaiting_input':
      return {
        tone: 'waiting',
        label: 'Waiting on a permission prompt',
        facts: `${age ? `${age} · ` : ''}answer it in Allele`,
      }
    case 'finished':
      return {
        tone: 'finished',
        label: 'Finished its turn',
        facts: age ? `${age} ago, waiting for a prompt` : 'waiting for a prompt',
      }
    case 'gone':
      /*
       * **Suspended is not the same as gone in Allele, and the strip says which.** A
       * suspended session can be resumed there; a done one, or one Allele has no record
       * of, cannot. Neither will pick this review up on its own, which is why both read
       * as the same state.
       */
      if (reading.allele_state === 'suspended') {
        return {
          tone: 'gone',
          label: 'Session not running',
          facts: 'suspended in Allele · nothing will pick this review up until it is resumed',
        }
      }
      return {
        tone: 'gone',
        label: 'Session gone',
        facts: reading.allele_state != null
          ? `${reading.allele_state} in Allele · nothing will pick this review up`
          : `${(mac && reading.detail) || 'Allele has no session with this id'} · nothing will pick this review up`,
      }
    case 'unreachable':
      if (mac) {
        return {
          tone: 'unreachable',
          label: `Cannot reach ${mac}`,
          facts: 'the session may still be at work there',
        }
      }
      return {
        tone: 'unreachable',
        label: 'Can\'t reach Allele',
        facts: 'nothing on this page waits on it',
      }
    case 'unknown':
    default:
      return {
        tone: 'unknown',
        label: 'Unknown',
        facts: reading.detail ?? 'Allele\'s answer could not be read, so this is not a guess',
      }
  }
}

/**
 * Whether a reading is an answer about the session, as opposed to no answer.
 *
 * **What the draft page's forty-second sentence defers to.** That sentence guesses that
 * "the session may not be running" from silence on the record. Allele saying what the
 * session is doing makes the guess redundant, and wrong whenever the answer is "working".
 * Unreachable and unknown are not answers, so the guess stays for them, as it does with no
 * Allele at all.
 */
export function sessionAnswered(reading: SessionReading | null | undefined): boolean {
  return reading != null
    && (reading.status === 'running'
      || reading.status === 'awaiting_input'
      || reading.status === 'finished'
      || reading.status === 'gone')
}

/**
 * Whether one of the developer's messages has reached the session, in words. `null` for a
 * session's own reply, which is read by being on the page.
 *
 * **"Not delivered" only where there is a reason it cannot be**, from Allele: the session
 * is gone, or blocked on a permission prompt and so not reading anything. Otherwise an
 * unread message is "not read yet", and the line says when the review's session last
 * checked for messages (DEV-1381), which is the record's and needs no Allele:
 *
 * | Last check | Says |
 * |---|---|
 * | within {@link MESSAGES_CHECKED_WITHIN_SECONDS} | how long ago |
 * | longer ago than that | that the watcher may have stopped |
 * | never | that nothing has checked |
 *
 * Before this it said *Not read yet* and nothing else, so a stopped watcher looked exactly
 * like one between passes. Until the session read has answered at all it still says only
 * that, rather than claim nothing has checked.
 *
 * **Handed over, not read** (DEV-1383) comes first: with Allele present, the server asks
 * Allele to put a notice in front of the session, and the line says when it last did and,
 * after the first, how many times. A handover is not a reading, so the line still begins
 * "Not read yet". A question never handed over falls through to the last-checked lines,
 * unless its session is on a Mac that cannot be reached: then it waits for that Mac.
 */
export function deliveryLine(
  message: ReviewMessage,
  session: Pick<ReviewSession, 'reading' | 'messages_checked_at' | 'session_mac'> | null | undefined,
  now: Date = new Date(),
): string | null {
  if (message.author !== 'developer') return null
  if (message.read_at != null) {
    const when = agoLabel(message.read_at, now) ?? 'at an unrecorded time'
    return `Read by ${message.read_by_session ?? 'the session'} ${when}`
  }
  switch (session?.reading?.status) {
    case 'gone':
      return 'Not delivered · the session is gone, so nothing will read it'
    case 'awaiting_input':
      return 'Not delivered · the session is waiting on a permission prompt'
  }
  const handed = handedOverLine(message, now)
  if (handed != null) return handed
  if (message.kind === 'ask' && session?.session_mac && session.reading?.status === 'unreachable') {
    return `Cannot reach ${session.session_mac}. The question waits.`
  }
  if (session == null) return 'Not read yet'
  const waited = secondsSince(session.messages_checked_at, now)
  if (waited == null) return 'Not read yet · nothing has checked for messages on this review'
  if (waited <= MESSAGES_CHECKED_WITHIN_SECONDS) {
    return `Not read yet · the session last checked ${agoLabel(session.messages_checked_at, now)}`
  }
  return `Not read yet · the session hasn't checked for messages in ${durationLabel(waited)}, `
    + 'so its watcher may have stopped'
}

/** "Not read yet · handed to the session 20 sec ago", or `null` when it never has been. */
function handedOverLine(message: ReviewMessage, now: Date): string | null {
  const times = message.handed_over_count
  if (times < 1 || message.handed_over_at == null) return null
  const when = agoLabel(message.handed_over_at, now) ?? 'at an unrecorded time'
  return times === 1
    ? `Not read yet · handed to the session ${when}`
    : `Not read yet · handed to the session ${times} times, most recently ${when}`
}

/**
 * How long since the review's session last checked for messages before the page says its
 * watcher may have stopped. DEV-1381.
 *
 * **Fifteen minutes**, decided by Patrick on 23 November 2026. With no draft waiting, a
 * healthy watcher checks every `watch_interval_secs`, which is 300 seconds on the instance
 * the real example came from: a question asked just after a pass waited nearly five
 * minutes, and the watcher was fine. Fifteen minutes is three missed passes, and the same
 * 900 seconds as the dispatcher's `reemit_after_secs`. Like the fresh-session limit below,
 * it is a statement about the watcher, never a timeout: nothing is cancelled.
 */
export const MESSAGES_CHECKED_WITHIN_SECONDS = 15 * 60

/**
 * How long a fresh session may wait to be picked up before the page says it has not been.
 *
 * Two minutes: the dispatcher polls `work list` far more often than that, so a request
 * still waiting after it is a dispatcher that is stopped, or one too old to know the kind.
 * It is a statement about the dispatcher, never a timeout — nothing is cancelled.
 */
export const FRESH_SESSION_PICKED_UP_WITHIN_SECONDS = 120

/** What the page says about a fresh session the developer asked for, or `null` for none. */
export function freshSessionLine(
  fresh: FreshSessionState | null | undefined,
  now: Date = new Date(),
): { tone: 'waiting' | 'late' | 'declined', text: string } | null {
  if (fresh == null) return null
  if (fresh.declined_at != null) {
    return {
      tone: 'declined',
      text: `Not started · ${fresh.declined_reason ?? 'the dispatcher gave no reason'}`,
    }
  }
  const waited = secondsSince(fresh.requested_at, now) ?? 0
  const ago = agoLabel(fresh.requested_at, now) ?? 'just now'
  return waited < FRESH_SESSION_PICKED_UP_WITHIN_SECONDS
    ? {
        tone: 'waiting',
        text: `Asked for a fresh session ${ago} · the dispatcher checks the old one is gone, `
          + 'then starts one',
      }
    : {
        tone: 'late',
        text: `Asked for a fresh session ${ago}, not picked up · the dispatcher may not be `
          + 'running, or may be too old to know this request',
      }
}
