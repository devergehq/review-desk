/*
 * Tell the server when somebody types or clicks — DEV-1643. `utils/useReport.ts` says when a
 * report is due; this listens, and knows where words can be.
 */
import { reportUse } from '~/data/api'
import { sampleWanted } from '~/data/source'
import { questionHeld } from '~/composables/useAskBox'
import { useReport, wordsOnThePage } from '~/utils/useReport'

export default defineNuxtPlugin((app) => {
  /* Invented records have no server behind them. */
  if (sampleWanted()) return

  const report = useReport(
    () => wordsOnThePage(document) || questionHeld(app.payload.state),
    unsent => void reportUse(unsent),
  )

  /* After the page has handled it, so a key that clears a field is seen to have cleared it. */
  const used = () => setTimeout(report.used)
  for (const event of ['keydown', 'pointerdown', 'input']) {
    window.addEventListener(event, used, { capture: true, passive: true })
  }
  window.addEventListener('pagehide', report.left)
})
