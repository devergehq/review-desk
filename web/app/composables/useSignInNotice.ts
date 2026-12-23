import type { SignInNotice } from '~/utils/signInLink'

/** What came of the last sign-in link, for the layout to show. Null says nothing. */
export function useSignInNotice() {
  return useState<SignInNotice | null>('sign-in-notice', () => null)
}
