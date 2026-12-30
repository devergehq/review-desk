import type { SignInNotice, SignInState } from '~/utils/signInLink'

/** What came of the last sign-in link, for the layout to show. Null says nothing. */
export function useSignInNotice() {
  return useState<SignInNotice | null>('sign-in-notice', () => null)
}

/**
 * Whether this browser is signed in, as the server last said it, for the tag in the sidebar and
 * the phone's bar (DEV-1941). **Null claims neither**: not asked yet, or no answer. It only
 * shows something. Every sign-off is still checked by the server.
 */
export function useSignInState() {
  return useState<SignInState | null>('sign-in-state', () => null)
}

/** That a restart ended the sign-in, and how to sign in again. Null while it has not. */
export function useSignInEnded() {
  return useState<string | null>('sign-in-ended', () => null)
}

/**
 * Why nothing can be signed off from the Mac this page is open on, as the desk itself last said
 * it -- DEV-2056. `<SignOffWhy>` shows it in place of a button. Null: it may. Undefined: not
 * asked yet. An answer that does not come changes nothing here.
 */
export function useNoSignOff() {
  return useState<string | null | undefined>('no-sign-off', () => undefined)
}
