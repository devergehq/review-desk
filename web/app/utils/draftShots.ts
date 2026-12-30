/**
 * **The screenshots a signed-off review carries** — DEV-1554, S25.
 *
 * The body the developer signs off already links each attached screenshot at its raw
 * `pr-assets` address; `review-desk post` commits the image there at sign-off and not
 * before. So the address does not answer yet, and the rendered preview draws the image from
 * this machine's copy of the run instead. The *Markdown* view keeps the address: that is the
 * text that posts. Never the run's page as an image's source: it is private.
 *
 * A repository may take no images (`repo pr-assets --folder link`). Its screenshots carry a
 * `page_url`: the review links the item there, and nothing is committed.
 */

import type { DraftScreenshot } from '~/types/desk'
import { changeNote } from '~/utils/evidence'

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
    if (shot.refused != null || shot.page_url != null) continue
    const here = local(shot)
    if (here) out = out.split(`(${shot.raw_url})`).join(`(${here})`)
  }
  return out
}

export interface ShotsCheck {
  /** `1 to attach`, `2 to attach, 1 not`, or `2 to link`. */
  value: string
  failing: boolean
  /** One line per refused screenshot: its id and why. */
  refused: string[]
  /** One line per attached screenshot that may show a later run, or was not checked. Not for a
   * linked one: nothing from this machine is sent, and the run's page has its own picture. */
  changed: string[]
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
  const verb = shots.some(shot => shot.page_url != null) ? 'link' : 'attach'
  return {
    value: refused.length ? `${attached} to ${verb}, ${refused.length} not` : `${attached} to ${verb}`,
    failing: refused.length > 0,
    refused: refused.map(shot => `${shot.id} is not attached: ${shot.refused}`),
    changed: shots
      .filter(shot => shot.refused == null && shot.page_url == null && changeNote(shot.may_have_changed))
      .map(shot => `${shot.id}: ${changeNote(shot.may_have_changed)}`),
  }
}

/** The folders of `pr-assets` the attached screenshots go in: `pr-62/`, `BAKE-41/`. */
export function shotFolders(shots: readonly DraftScreenshot[]): string[] {
  return [...new Set(shots
    .filter(shot => shot.refused == null && shot.page_url == null)
    .map(shot => `${shot.asset_path.split('/').slice(0, -1).join('/')}/`))]
}

/**
 * S25's notice under the preview: what signing off commits, where, and that nothing is
 * pushed before. When the repository takes links, that no image goes there and who can open
 * them. Null when nothing is attached.
 */
export function shotsNotice(shots: readonly DraftScreenshot[], repo: string, posted: boolean): string | null {
  const carried = distinctShots(shots).filter(shot => shot.refused == null)
  const ids = carried.map(shot => shot.id)
  if (ids.length === 0) return null
  const folders = shotFolders(shots).map(folder => `pr-assets/${folder}`).join(', ')
  const list = ids.length === 1 ? ids[0] : `${ids.slice(0, -1).join(', ')} and ${ids.at(-1)}`
  if (carried.some(shot => shot.page_url != null)) {
    return `The review links ${list} on the evidence page. No image is committed to ${repo}. Only people the page is shared with can open ${ids.length === 1 ? 'it' : 'them'}.`
  }
  return posted
    ? `${list} ${ids.length === 1 ? 'was' : 'were'} committed to ${folders} in ${repo}, and the review links ${ids.length === 1 ? 'it' : 'them'}.`
    : `Signing off commits ${list} to ${folders} in ${repo}, and the review links ${ids.length === 1 ? 'it' : 'them'} there. Anyone who can see the PR sees ${ids.length === 1 ? 'it' : 'them'}. Nothing is pushed before you sign.`
}
