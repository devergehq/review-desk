import type { SignInNotice } from '~/utils/signInLink'

/** What came of the last sign-in link, for the layout to show. Null says nothing. */
export function useSignInNotice() {
  return useState<SignInNotice | null>('sign-in-notice', () => null)
}

/** That a restart ended the sign-in, and how to sign in again. Null while it has not. */
export function useSignInEnded() {
  return useState<string | null>('sign-in-ended', () => null)
}
