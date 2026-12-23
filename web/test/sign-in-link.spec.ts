import { describe, expect, it } from 'vitest'

import { endedWords } from '../app/utils/signInLink'

/* The words are agreed with Drafting Desk — DEV-1682. */
describe('what the page says when the sign-in has ended', () => {
  it('sends somebody to where their next link comes from', () => {
    expect(endedWords(true)).toBe('Your sign-in has ended. Click Open on Review Desk in the '
      + 'Millryte menu to sign in again. Text you have not sent stays on this page.')
    expect(endedWords(false)).toBe('Your sign-in has ended. Open the new link that '
      + '`review-desk serve` printed to sign in again. Text you have not sent stays on this page.')
  })
})
