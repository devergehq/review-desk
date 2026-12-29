import { describe, expect, it } from 'vitest'

import { fault, millryteSays } from '../app/data/fault'
import { endedWords, failedWords, howToSignIn, millryteFailedWords } from '../app/utils/signInLink'

/* The words are agreed with Drafting Desk — DEV-1682. */
describe('what the page says when the sign-in has ended', () => {
  it('sends somebody to where their next link comes from', () => {
    expect(endedWords(true)).toBe('Your sign-in has ended. Click Review Desk in the '
      + 'Millryte menu to sign in again. Text you have not sent stays on this page.')
    expect(endedWords(false)).toBe('Your sign-in has ended. Open the new link that '
      + '`review-desk serve` printed to sign in again. Text you have not sent stays on this page.')
  })
})

/* DEV-1941. */
describe('how somebody who is not signed in gets to be', () => {
  it('names the menu under the app, and the command without it', () => {
    expect(howToSignIn(true)).toBe('To sign in, click Review Desk in the Millryte menu.')
    expect(howToSignIn(false)).toBe('To sign in, open the link that `review-desk serve` printed. '
      + 'A link works once: restart it for a new one.')
  })
})

describe('what the page says when a link did not sign anybody in', () => {
  it.each(['unreachable', 'not_done', 'done', 'unknown'])('Millryte answered: %s', (word) => {
    const error = millryteSays(word, 'Tower cannot be reached.', 503)
    expect(millryteFailedWords(error, false), 'the desk says so')
      .toEqual({ text: 'You are not signed in. Open Review Desk from the Millryte menu again.', problem: true })
    expect(millryteFailedWords(error, true), 'signed in from an earlier link').toBeNull()
    expect(millryteFailedWords(error, null), 'nobody could say')
      .toEqual({ text: 'Tower cannot be reached.', problem: true, untilKnown: true })
  })

  it('says as before that nothing answered, or what the server said', () => {
    expect(failedWords(fault('unreachable', 'Nothing is listening on this address.')))
      .toBe('The sign-in did not reach Review Desk. Open a new link.')
    expect(failedWords(fault('not_the_developer', 'that link has been used')))
      .toBe('That link has been used.')
  })
})
