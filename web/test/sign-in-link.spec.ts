import { describe, expect, it } from 'vitest'

import { endedWords, howToSignIn } from '../app/utils/signInLink'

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
