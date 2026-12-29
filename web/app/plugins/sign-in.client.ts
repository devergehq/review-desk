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
 * **The tag that says "Signed in" is only ever the last answer** (DEV-1941). A question that gets
 * none clears it, and so does leaving the tab, where nothing is asked.
 *
 * **It runs before the router, and hears `popstate` before the router does.** The router
 * keeps the address in `history.state` and writes it back into the history on the next
 * click, so an address it saw with the token on it would put the token back.
 */
import { getDeveloper, signIn } from '~/data/api'
import { asDeskError } from '~/data/fault'
import { sampleWanted } from '~/data/source'
import { endedWords, failedWords, millryteFailedWords, NOT_SIGNED_IN, signInToken, type SignInNotice } from '~/utils/signInLink'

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
    const state = useSignInState()
    const noSignOff = useNoSignOff()

    /** Links are numbered: only the newest may write the notice (DEV-1682). */
    let links = 0
    /** Links being traded now. Until each is settled, nothing is said about the sign-in. */
    let trading = 0
    /** Questions are numbered too, so an answer from before a newer one is not believed. */
    let asked = 0
    let heard = 0

    /**
     * Ask whether the sign-in still works. **Only the server's own answer changes the notices**:
     * a server that is down for a moment leaves them as they are. The tag claims nothing then.
     */
    async function ask() {
      if (trading > 0 || document.hidden) return
      const mine = ++asked
      try {
        const who = await getDeveloper()
        if (mine < heard || trading > 0) return
        heard = mine
        /* What was wrong with a link matters only to somebody who is not signed in. */
        if (who.developer && notice.value?.problem) notice.value = null
        /* The desk can be asked again, so what Millryte said of it is over. */
        if (notice.value?.untilKnown) notice.value = { text: NOT_SIGNED_IN, problem: true }
        /* "You are signed in." is not true any more, and would cover this. */
        if (who.ended && notice.value?.problem === false) notice.value = null
        ended.value = who.ended ? endedWords(who.app) : null
        state.value = { developer: who.developer, app: who.app }
        noSignOff.value = who.no_sign_off
      }
      catch {
        /* The page's own reads say what is wrong. An answer older than this is not news. */
        if (mine < heard || trading > 0) return
        heard = mine
        state.value = null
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
        ended.value = null
        state.value = { developer: true, app: state.value?.app ?? false }
        if (!already && open) say({ text: 'You are signed in.', problem: false })
        else if (notice.value?.problem) say(null)
      }
      catch (thrown) {
        const error = asDeskError(thrown)
        if (error.code === 'not_the_developer' && !again) {
          setTimeout(() => void trade(token, open, mine, true), 1_000)
          return
        }
        if (error.code === 'millryte') {
          /* The page does not wait for this one either. */
          void getDeveloper().then(who => who.developer, () => null).then((signedIn) => {
            say(millryteFailedWords(error, signedIn))
            trading -= 1
            void ask()
          })
          return
        }
        say({ text: failedWords(error), problem: true })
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
      /* Refused although the page offered it: the right was taken away since it last asked. */
      watch(signOffsRefused, () => void ask())
      document.addEventListener('visibilitychange', () => {
        /*
         * Nothing is asked while the tab is hidden, so what it said is old on the way back. An
         * answer still on its way, or one that came meanwhile, does not count either.
         */
        heard = ++asked
        state.value = null
        void ask()
      })
    }

    const token = takeToken()
    if (token) await trade(token, false)
    else if (!sampleWanted()) void ask()
  },
})
