/*
 * The token in a sign-in link, and the address without it. No DOM and no Nuxt, so the unit
 * suite can read it.
 */

import type { DeskError } from '~/types/desk'
import { sentence } from './format'

const FRAGMENT = /(?:^#|&)sign-in=([0-9a-f]{32,})(?:&|$)/

/** The one-time token in an address's fragment, or null when it holds none. */
export function signInToken(hash: string): string | null {
  return FRAGMENT.exec(hash)?.[1] ?? null
}

/** What the page says after a link was tried. `problem` when it did not sign anybody in. */
export interface SignInNotice {
  text: string
  problem: boolean
  /** Millryte's sentence, said while nobody could say who is signed in. */
  untilKnown?: true
}

/** What the server last said about this browser. The page keeps null while it has no answer. */
export interface SignInState {
  developer: boolean
  /** Whether the Millryte app runs this desk: then a sign-in link comes from its menu. */
  app: boolean
}

/** How somebody who is not signed in gets to be. A link works once. */
export function howToSignIn(app: boolean): string {
  return app
    ? 'To sign in, click Review Desk in the Millryte menu.'
    : 'To sign in, open the link that `review-desk serve` printed. A link works once: '
      + 'restart it for a new one.'
}

/** What the page says when a link did not sign anybody in. */
export function failedWords(error: DeskError): string {
  return error.code === 'unreachable'
    ? 'The sign-in did not reach Review Desk. Open a new link.'
    : sentence(error.message)
}

/** What somebody hears whose link Millryte answered for, once the desk says they are not signed in. */
export const NOT_SIGNED_IN = 'You are not signed in. Open Review Desk from the Millryte menu again.'

/**
 * What the page says when Millryte answered in place of the desk, or null for nothing.
 *
 * The browser may be signed in already, from an earlier link. So the desk is asked, and
 * `signedIn` is its answer. Null means that nobody could say: then neither does the page, and
 * Millryte's own sentence stands.
 */
export function millryteFailedWords(error: DeskError, signedIn: boolean | null): SignInNotice | null {
  if (signedIn == null) return { text: error.message, problem: true, untilKnown: true }
  return signedIn ? null : { text: NOT_SIGNED_IN, problem: true }
}

/** What the page says while the sign-in is ended. Drafting Desk says the same of itself. */
export function endedWords(app: boolean): string {
  const how = app
    ? 'Click Review Desk in the Millryte menu to sign in again.'
    : 'Open the new link that `review-desk serve` printed to sign in again.'
  return `Your sign-in has ended. ${how} Text you have not sent stays on this page.`
}
