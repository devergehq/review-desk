/*
 * When the page says that somebody is using it — DEV-1643.
 *
 * The Millryte app updates Review Desk at a quiet moment, and only a page can say what is
 * quiet: whether somebody has just typed or clicked, and whether words they typed have not
 * been sent. `POST /use` carries both.
 *
 * | What happened | What is sent |
 * |---|---|
 * | Typing or a click | One report, at most once a minute |
 * | Words begun inside that minute | One more when the minute ends, if they are still unsent |
 * | The words were sent, cleared, or left with the page | One report, at once |
 *
 * **A page nobody touches sends nothing.** The timers here only finish what a person began.
 */

/** The least time between two reports of use. */
export const ONE_MINUTE = 60_000

/** How often to look whether unsent words have gone, while there are some. */
const LOOK_AGAIN = 1_000

/** Text fields. A field marked `data-filter` narrows a list and is never sent. */
const FIELDS = 'textarea, input[type="text"], input:not([type])'

/** Whether a field on the page holds words. */
export function wordsOnThePage(page: ParentNode): boolean {
  return [...page.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>(FIELDS)].some(
    field =>
      !field.disabled
      && !field.readOnly
      && field.dataset.filter === undefined
      && field.value.trim().length > 0,
  )
}

export interface UseReport {
  /** Somebody typed or clicked. */
  used: () => void
  /** The page is going away, and its words with it. */
  left: () => void
}

/**
 * Decide when to `send`, given whether there are `unsent` words now.
 */
export function useReport(unsent: () => boolean, send: (unsent: boolean) => void): UseReport {
  let sentAt = Number.NEGATIVE_INFINITY
  let said = false
  let late: ReturnType<typeof setTimeout> | null = null
  let looking: ReturnType<typeof setInterval> | null = null

  function report(words: boolean) {
    if (late != null) clearTimeout(late)
    late = null
    sentAt = Date.now()
    said = words
    send(words)
    watchForTheEnd()
  }

  /* Words are cleared by the answer to a write, which is no event of the developer's. */
  function watchForTheEnd() {
    if (said && looking == null) {
      looking = setInterval(() => {
        if (!unsent()) report(false)
      }, LOOK_AGAIN)
    }
    if (!said && looking != null) {
      clearInterval(looking)
      looking = null
    }
  }

  return {
    used() {
      const words = unsent()
      const wait = sentAt + ONE_MINUTE - Date.now()
      if (wait <= 0 || (said && !words)) return report(words)
      if (words && !said && late == null) {
        late = setTimeout(() => {
          late = null
          if (unsent()) report(true)
        }, wait)
      }
    },
    left() {
      if (said) report(false)
    },
  }
}
