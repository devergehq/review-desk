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
