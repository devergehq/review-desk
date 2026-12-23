import mermaid from 'mermaid'

/**
 * Load mermaid, its flowchart grammar and its layout, for a `beforeAll` (DEV-1689).
 *
 * mermaid loads each of those the first time a diagram needs it, which takes most of a second
 * on a fast machine. Whichever test first opened a page with a diagram paid for it out of its
 * own five seconds, and ran out on a slow one.
 *
 * jsdom cannot draw, so the render ends in an error once everything is loaded. That error is
 * expected and dropped; `mermaid-figure.nuxt.spec.ts` is what tests drawing.
 */
export async function loadDiagrams(): Promise<void> {
  mermaid.initialize({ startOnLoad: false, suppressErrorRendering: true })
  await mermaid.render('load-diagrams', 'flowchart LR\n  A[Flour] --> B[Bread]').catch(() => {})
  document.getElementById('dload-diagrams')?.remove()
}

/** How long loading may take: it is not a test, and a cold run reads it all from disk. */
export const LOAD_MS = 60_000
