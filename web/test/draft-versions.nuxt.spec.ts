import { describe, expect, it } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'

import DraftVersions from '../app/components/DraftVersions.vue'
import type { DraftHistory, DraftVersion } from '../app/types/desk'
import { draftStory, savedLine, versionBy, versionNotes } from '../app/utils/draft'
import { dayAndTime } from '../app/utils/format'

/* DEV-1776: the line above the draft, and the way back to an earlier version. */

const AT = '2026-10-08T03:20:00Z'

function version(number: number, written_by: DraftVersion['written_by']): DraftVersion {
  return { version: number, written_by, written_at: AT, body: `Text of version ${number}.`, comments: [], changed_since: [] }
}

const history: DraftHistory = {
  story: 'edited',
  at: AT,
  meanwhile: null,
  versions: [
    { ...version(1, 'session'), comments: [{ finding_key: 'F2', title: 'Two bills', text: 'On the line.' }] },
    version(2, 'decision'),
    version(3, 'developer'),
  ],
}

const quiet = { settled: false, unsaved: false, working: false }

describe('whose text the draft is', () => {
  it('says nothing when the developer never edited it', () => {
    expect(draftStory({ ...history, story: null, at: null })).toEqual([])
  })

  it('says each case in its own words', () => {
    expect(draftStory(history)).toEqual([`You edited this draft on ${dayAndTime(AT)}.`])
    expect(draftStory({ ...history, story: 'brought_back' }))
      .toEqual([`You brought back an earlier version on ${dayAndTime(AT)}.`])
    expect(draftStory({ ...history, story: 'changes_taken_in' }))
      .toEqual(['The agent wrote a new draft. Your changes are in it.'])
    expect(draftStory({ ...history, story: 'changes_partly_taken_in' })).toEqual([
      'The agent wrote a new draft, but not every change of yours is in it. You’ll find your version under Earlier versions.',
    ])
    expect(draftStory({ ...history, story: 'rewritten_after_send_back' }))
      .toEqual(['The agent wrote a new draft after you sent it back. Your edited version is kept.'])
    expect(draftStory({ ...history, meanwhile: 2 })[1])
      .toBe('The agent also wrote a draft while you were typing. You’ll find it under Earlier versions.')
  })
})

describe('what a save says', () => {
  it('counts the findings that were edited', () => {
    const edits = (...seqs: number[]) => seqs.map(finding_seq => ({ finding_seq }))
    expect(savedLine([])).toBe('Saved.')
    expect(savedLine(edits(1))).toBe('Saved. Your edit to a finding counts as feedback.')
    expect(savedLine(edits(1, 1))).toBe('Saved. Your edits to a finding count as feedback.')
    expect(savedLine(edits(1, 2, 2))).toBe('Saved. Your edits to 2 findings count as feedback.')
  })
})

describe('the earlier versions', () => {
  it('lists them newest first, without the draft that is there now', async () => {
    const list = await mountSuspended(DraftVersions, { props: { history, ...quiet } })
    expect(list.find('summary').text()).toBe('Earlier versions · 2')
    expect(list.findAll('.number').map(one => one.text())).toEqual(['Version 2', 'Version 1'])
    expect(list.text()).toContain(versionBy(version(2, 'decision')))
  })

  it('shows the text of one, with what it said on the code', async () => {
    const list = await mountSuspended(DraftVersions, { props: { history, ...quiet } })
    expect(list.text()).not.toContain('Text of version 1.')
    await list.findAll('.version details')[1]!.trigger('toggle')
    expect(list.text()).toContain('Text of version 1.')
    expect(list.text()).toContain('F2 · Two bills')
    expect(list.text()).toContain('On the line.')
  })

  it('brings back the one that was pressed', async () => {
    const list = await mountSuspended(DraftVersions, { props: { history, ...quiet } })
    await list.findAll('button')[1]!.trigger('click')
    expect(list.emitted('bringBack')).toEqual([[1]])
  })

  it('says before the press what a version would undo', async () => {
    const since = [
      { finding_key: 'F2', change: 'taken_out_by_developer' as const, was: null, now: null },
      { finding_key: 'F3', change: 'taken_out' as const, was: null, now: null },
      { finding_key: 'F4', change: 'regraded' as const, was: 'should' as const, now: 'nit' as const },
    ]
    const notes = [
      'F2 is in this text, although you took it out later. It would post again.',
      'F3 is in this text, although it was taken out later. It would post again.',
      'This text still says Should for F4. You changed it to Nit later.',
    ]
    const [first, ...rest] = history.versions
    const told = { ...history, versions: [{ ...first!, changed_since: since }, ...rest] }
    expect(versionNotes(told.versions[0]!)).toEqual(notes)

    const list = await mountSuspended(DraftVersions, { props: { history: told, ...quiet } })
    const [second, one] = list.findAll('.version')
    expect(one!.findAll('.note').map(note => note.text())).toEqual(notes)
    expect(one!.find('details').attributes('open')).toBeUndefined()
    expect(second!.findAll('.note')).toHaveLength(0)
    expect(list.find('.help').text().replace(/\s+/g, ' ')).toBe(
      'Bringing a version back keeps the draft you have now in this list. You get the text as it was then.',
    )

    /* Nothing comes back into a draft that is signed off, so nothing would post again. */
    const settled = await mountSuspended(DraftVersions, { props: { history: told, ...quiet, settled: true } })
    expect(settled.findAll('.note')).toHaveLength(0)
  })

  it('waits while there is unsaved typing, and offers nothing once it is signed off', async () => {
    const unsaved = await mountSuspended(DraftVersions, { props: { history, ...quiet, unsaved: true } })
    expect(unsaved.findAll('button').every(one => one.attributes('disabled') !== undefined)).toBe(true)
    expect(unsaved.text()).toContain('Save or discard your changes first.')

    const settled = await mountSuspended(DraftVersions, { props: { history, ...quiet, settled: true } })
    expect(settled.findAll('button')).toHaveLength(0)
    expect(settled.findAll('.version')).toHaveLength(2)
  })

  it('draws nothing for a draft that never changed', async () => {
    const one = { ...history, story: null, at: null, versions: [version(1, 'session')] }
    const list = await mountSuspended(DraftVersions, { props: { history: one, ...quiet } })
    expect(list.text()).toBe('')
  })
})
