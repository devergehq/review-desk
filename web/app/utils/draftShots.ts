/**
 * **The screenshots a signed-off review carries** — DEV-1554, S25.
 *
 * The body the developer signs off already links each attached screenshot at its raw
 * `pr-assets` address; `review-desk post` commits the image there at sign-off and not
 * before. So the address does not answer yet, and the rendered preview draws the image from
 * this machine's copy of the run instead. The *Markdown* view keeps the address: that is the
 * text that posts. Never the run's page as the source: it is private.
 */

import type { DraftScreenshot } from '~/types/desk'

/**
 * `markdown` with each attached screenshot's raw address swapped for where this machine
 * serves it. A screenshot with no local address (sample mode) keeps its raw one.
 */
export function previewShots(
  markdown: string,
  shots: readonly DraftScreenshot[],
  local: (shot: DraftScreenshot) => string | null,
): string {
  let out = markdown
  for (const shot of shots) {
    if (shot.refused != null) continue
    const here = local(shot)
    if (here) out = out.split(`(${shot.raw_url})`).join(`(${here})`)
  }
  return out
}

export interface ShotsCheck {
  /** `1 to attach`, `2 to attach, 1 not`. */
  value: string
  failing: boolean
  /** One line per refused screenshot: its id and why. */
  refused: string[]
}

/**
 * Each image once, in the order first cited. **Two findings citing E-87 attach one file**: the
 * body links it under each, and `post` commits it once.
 */
export function distinctShots(shots: readonly DraftScreenshot[]): DraftScreenshot[] {
  const seen = new Set<string>()
  return shots.filter(shot => !seen.has(shot.id) && seen.add(shot.id) !== undefined)
}

/** S25's check, *Screenshots, checked for secrets*; null when the draft carries none. */
export function shotsCheck(all: readonly DraftScreenshot[]): ShotsCheck | null {
  const shots = distinctShots(all)
  if (shots.length === 0) return null
  const refused = shots.filter(shot => shot.refused != null)
  const attached = shots.length - refused.length
  return {
    value: refused.length ? `${attached} to attach, ${refused.length} not` : `${attached} to attach`,
    failing: refused.length > 0,
    refused: refused.map(shot => `${shot.id} is not attached: ${shot.refused}`),
  }
}

/** The folders of `pr-assets` the attached screenshots go in: `pr-62/`, `BAKE-1971/`. */
export function shotFolders(shots: readonly DraftScreenshot[]): string[] {
  return [...new Set(shots
    .filter(shot => shot.refused == null)
    .map(shot => `${shot.asset_path.split('/').slice(0, -1).join('/')}/`))]
}

/**
 * S25's notice under the preview: what signing off commits, where, and that nothing is
 * pushed before. Null when nothing is attached.
 */
export function shotsNotice(shots: readonly DraftScreenshot[], repo: string, posted: boolean): string | null {
  const ids = distinctShots(shots).filter(shot => shot.refused == null).map(shot => shot.id)
  if (ids.length === 0) return null
  const folders = shotFolders(shots).map(folder => `pr-assets/${folder}`).join(', ')
  const list = ids.length === 1 ? ids[0] : `${ids.slice(0, -1).join(', ')} and ${ids.at(-1)}`
  return posted
    ? `${list} ${ids.length === 1 ? 'was' : 'were'} committed to ${folders} in ${repo}, and the review links ${ids.length === 1 ? 'it' : 'them'}.`
    : `Signing off commits ${list} to ${folders} in ${repo}, and the review links ${ids.length === 1 ? 'it' : 'them'} there. Anyone who can see the PR sees ${ids.length === 1 ? 'it' : 'them'}. Nothing is pushed before you sign.`
}
