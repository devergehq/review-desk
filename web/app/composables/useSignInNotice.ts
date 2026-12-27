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
