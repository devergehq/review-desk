/*
 * The sign-in link: trade its one-time token for the developer's cookie — DEV-1346.
 *
 * `review-desk serve` prints the dashboard's URL with `#sign-in=<token>` on it, to its own
 * terminal and nowhere else, or the Millryte app opens it. A fragment is never sent to a
 * server, so the token is in no request log; this reads it, takes it out of the address bar
 * before anything else happens — so it is not left in the browser's history even if the
 * trade fails — and trades it at `POST /developer/sign-in`. The answer sets an `HttpOnly;
 * SameSite=Strict` cookie that no script here can read, and every sign-off sends it from
 * then on.
 *
 * **Awaited when the page loads**, so the first screen cannot offer an act before the cookie
 * is there.
 *
 * **A link opened in a tab that already shows the page changes only the fragment**, and
 * loads nothing (DEV-1676). So this listens too, and the page and the words typed on it stay.
 *
 * **It runs before the router, and hears `popstate` before the router does.** The router
 * keeps the address in `history.state` and writes it back into the history on the next
 * click, so an address it saw with the token on it would put the token back.
 */
import { signIn } from '~/data/api'
import { asDeskError } from '~/data/fault'
import { sentence } from '~/utils/format'
import { signInToken } from '~/utils/signInLink'

/** Take the token out of the address, and hand it over. */
function takeToken(): string | null {
  const token = signInToken(window.location.hash)
  if (token) {
    window.history.replaceState(
      window.history.state,
      '',
      `${window.location.pathname}${window.location.search}`,
    )
  }
  return token
}

export default defineNuxtPlugin({
  name: 'sign-in',
  /* Nuxt's router is `enforce: 'pre'`, which is -20. */
  order: -30,
  async setup() {
    const notice = useSignInNotice()

    /**
     * Trade it, and say what came of it. The server's refusal says where a new link is.
     *
     * **A refused link is tried once more, a moment later.** Browsers load a link twice, and
     * the other tab may be signing in just now. The server then answers that this browser is
     * signed in already, and nothing is said. The page does not wait for the second try.
     */
    async function trade(token: string, open: boolean, again = false) {
      try {
        const { already } = await signIn(token)
        if (already || !open) {
          if (notice.value?.problem) notice.value = null
        }
        else {
          notice.value = { text: 'You are signed in.', problem: false }
        }
      }
      catch (thrown) {
        const error = asDeskError(thrown)
        if (error.code === 'not_the_developer' && !again) {
          setTimeout(() => void trade(token, open, true), 1_000)
          return
        }
        notice.value = {
          text: error.code === 'unreachable'
            ? 'The sign-in did not reach Review Desk. Open a new link.'
            : sentence(error.message),
          problem: true,
        }
      }
    }

    const arrived = () => {
      const token = takeToken()
      if (token) void trade(token, true)
    }
    window.addEventListener('popstate', arrived, { capture: true })
    window.addEventListener('hashchange', arrived)

    const token = takeToken()
    if (token) await trade(token, false)
  },
})
