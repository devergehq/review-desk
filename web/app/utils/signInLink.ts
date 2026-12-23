/*
 * The token in a sign-in link, and the address without it. No DOM and no Nuxt, so the unit
 * suite can read it.
 */

const FRAGMENT = /(?:^#|&)sign-in=([0-9a-f]{32,})(?:&|$)/

/** The one-time token in an address's fragment, or null when it holds none. */
export function signInToken(hash: string): string | null {
  return FRAGMENT.exec(hash)?.[1] ?? null
}

/** What the page says after a link was tried. `problem` when it did not sign anybody in. */
export interface SignInNotice {
  text: string
  problem: boolean
}

/** What the page says while the sign-in is ended. Drafting Desk says the same of itself. */
export function endedWords(app: boolean): string {
  const how = app
    ? 'Click Open on Review Desk in the Millryte menu to sign in again.'
    : 'Open the new link that `review-desk serve` printed to sign in again.'
  return `Your sign-in has ended. ${how} Text you have not sent stays on this page.`
}
