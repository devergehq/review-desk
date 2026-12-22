import { describe, expect, it } from 'vitest'
import { distinctShots, previewShots, shotFolders, shotsCheck, shotsNotice } from '../app/utils/draftShots'
import type { DraftScreenshot } from '../app/types/desk'

const RAW = 'https://raw.githubusercontent.com/acme/portal/pr-assets'
function shot(id: string, finding_seq: number, folder = 'pr-62', refused: string | null = null): DraftScreenshot {
  return {
    finding_seq, id, run: 3, head_sha: '0077f5d', caption: 'Withdraw', file: `shots/${id}.png`,
    asset_path: `${folder}/${id}-withdraw.png`, raw_url: `${RAW}/${folder}/${id}-withdraw.png`, refused,
  }
}

describe('the screenshots a draft carries (DEV-1554, S25)', () => {
  it('previews an attached image from this machine, and leaves a refused one alone', () => {
    const shots = [shot('E-1', 1), shot('E-2', 1, 'pr-62', 'a token at headers.Authorization')]
    const body = `![E-1](${shots[0]!.raw_url})\n![E-2](${shots[1]!.raw_url})`
    const out = previewShots(body, shots, one => `/local/${one.id}`)
    expect(out).toBe(`![E-1](/local/E-1)\n![E-2](${shots[1]!.raw_url})`)
  })

  it('keeps the raw address when there is no local copy to show', () => {
    const shots = [shot('E-1', 1)]
    const body = `![E-1](${shots[0]!.raw_url})`
    expect(previewShots(body, shots, () => null)).toBe(body)
  })

  it('counts an image two findings cite once', () => {
    const shots = [shot('E-87', 1), shot('E-87', 3), shot('E-90', 3)]
    expect(distinctShots(shots).map(one => one.id)).toEqual(['E-87', 'E-90'])
    expect(shotsCheck(shots)).toEqual({ value: '2 to attach', failing: false, refused: [] })
  })

  it('names each refused image and why, and fails the check', () => {
    const check = shotsCheck([shot('E-1', 1), shot('E-2', 2, 'pr-62', 'file no longer on this machine')])
    expect(check).toEqual({
      value: '1 to attach, 1 not',
      failing: true,
      refused: ['E-2 is not attached: file no longer on this machine'],
    })
  })

  it('draws no check for a draft with no screenshots', () => {
    expect(shotsCheck([])).toBeNull()
    expect(shotsNotice([], 'acme/portal', false)).toBeNull()
  })

  it('says what signing off commits, to the folder the repository uses', () => {
    expect(shotFolders([shot('E-1', 1, 'BAKE-1971')])).toEqual(['BAKE-1971/'])
    expect(shotsNotice([shot('E-1', 1, 'BAKE-1971'), shot('E-2', 2, 'BAKE-1971'), shot('E-1', 3, 'BAKE-1971')], 'acme/portal', false))
      .toBe('Signing off commits E-1 and E-2 to pr-assets/BAKE-1971/ in acme/portal, and the review links them there. Anyone who can see the PR sees them. Nothing is pushed before you sign.')
  })

  it('says it was committed once posted', () => {
    expect(shotsNotice([shot('E-1', 1)], 'acme/portal', true))
      .toBe('E-1 was committed to pr-assets/pr-62/ in acme/portal, and the review links it.')
  })

  it('leaves a refused image out of the notice', () => {
    expect(shotsNotice([shot('E-1', 1, 'pr-62', 'a token')], 'acme/portal', false)).toBeNull()
  })
})
