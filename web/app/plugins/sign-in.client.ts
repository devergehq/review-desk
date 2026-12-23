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
 * **A restart ends every sign-in, and the cookie cannot be read here**, so the page asks the
 * server while it is on screen, and says when it has ended (DEV-1682).
 *
 * **It runs before the router, and hears `popstate` before the router does.** The router
 * keeps the address in `history.state` and writes it back into the history on the next
 * click, so an address it saw with the token on it would put the token back.
 */
import { getDeveloper, signIn } from '~/data/api'
import { asDeskError } from '~/data/fault'
import { sampleWanted } from '~/data/source'
import { sentence } from '~/utils/format'
import { endedWords, signInToken, type SignInNotice } from '~/utils/signInLink'

/** How often the page asks whether a restart ended the sign-in. Drafting Desk asks as often. */
const ASK_EVERY = 5_000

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
    const ended = useSignInEnded()

    /** Links are numbered: only the newest may write the notice (DEV-1682). */
    let links = 0
    /** Links being traded now. Until each is settled, nothing is said about the sign-in. */
    let trading = 0
    /** Questions are numbered too, so an answer from before a newer one is not believed. */
    let asked = 0
    let heard = 0
    /** What the server last said. Null until it has. */
    let signedIn: boolean | null = null

    /**
     * Ask whether the sign-in still works. **Only the server's own answer changes anything**:
     * a server that is down for a moment leaves the page as it is.
     */
    async function ask() {
      if (trading > 0 || document.hidden) return
      const mine = ++asked
      try {
        const who = await getDeveloper()
        if (mine < heard || trading > 0) return
        heard = mine
        /* Another tab signed in, so what was wrong with a link here matters no more. */
        if (who.developer && signedIn === false && notice.value?.problem) notice.value = null
        signedIn = who.developer
        /* "You are signed in." is not true any more, and would cover this. */
        if (who.ended && notice.value?.problem === false) notice.value = null
        ended.value = who.ended ? endedWords(who.app) : null
      }
      catch {
        /* The page's own reads say what is wrong. */
      }
    }

    /**
     * Trade a token for the cookie. `open`: the page was on screen already, so nothing else
     * would show that it worked.
     *
     * **A refused link is tried once more, a moment later.** Browsers load a link twice, and
     * the other tab may be signing in just now. The server then answers that this browser is
     * signed in already, and nothing is said. The page does not wait for the second try.
     */
    async function trade(token: string, open: boolean, mine = ++links, again = false) {
      if (!again) trading += 1
      const say = (words: SignInNotice | null) => {
        if (mine === links) notice.value = words
      }
      try {
        const { already } = await signIn(token)
        /* An answer too, and newer than any question asked before it. */
        heard = ++asked
        signedIn = true
        ended.value = null
        if (!already && open) say({ text: 'You are signed in.', problem: false })
        else if (notice.value?.problem) say(null)
      }
      catch (thrown) {
        const error = asDeskError(thrown)
        if (error.code === 'not_the_developer' && !again) {
          setTimeout(() => void trade(token, open, mine, true), 1_000)
          return
        }
        say({
          text: error.code === 'unreachable'
            ? 'The sign-in did not reach Review Desk. Open a new link.'
            : sentence(error.message),
          problem: true,
        })
      }
      trading -= 1
      void ask()
    }

    const arrived = () => {
      const token = takeToken()
      if (token) void trade(token, true)
    }
    window.addEventListener('popstate', arrived, { capture: true })
    window.addEventListener('hashchange', arrived)

    /* Invented records have no server behind them. */
    if (!sampleWanted()) {
      setInterval(ask, ASK_EVERY)
      window.addEventListener('focus', ask)
      document.addEventListener('visibilitychange', ask)
    }

    const token = takeToken()
    if (token) await trade(token, false)
    else if (!sampleWanted()) void ask()
  },
})
