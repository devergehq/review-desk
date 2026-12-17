import { describe, expect, it } from 'vitest'

import { loadSource } from '../app/data/sample'
import {
  answerFacts,
  approachMeta,
  BAND_OF_STEP,
  bandLabel,
  CASE_BANDS,
  criterionObserved,
  criterionWhere,
  notVerified,
  bottomLine,
  builtHeading,
  CASE_STEPS,
  fixedByLabel,
  fixesOf,
  foldSummary,
  isCaseStep,
  partsFixing,
} from '../app/utils/theCase'

import type { AcceptanceCriterion, Brief, ReviewLayerState } from '../app/types/desk'
import { fiveQuestions } from '../app/utils/overview'

/*
 * **The rules behind the case page's opening line, tested without rendering anything.**
 *
 * Patrick asked for the line on 16 October 2026 and set one condition on it: it is derived
 * from existing review data — no new session-written summary and **no new field** — and a
 * fact that cannot be derived is left out rather than guessed at. That condition is what
 * every test here is about: each fact is a separate test of the record, so a brief half way
 * through being written draws the facts it has earned and no others.
 *
 * Review 41 is the contract's invented example at real length, the same brief
 * `contract/examples/confirmBrief.response.real-length.json` holds. The synthetic briefs
 * below are for the states no fixture has.
 */

/** The review carrying the structured brief at real length. */
const STRUCTURED = 41

function fixture(id: number): Brief {
  const found = loadSource().reviews.find(review => review.review.id === id)
  if (!found?.brief) throw new Error(`the fixtures hold no brief for review ${id}`)
  return found.brief
}

/** A brief with nothing in it, to add exactly the fields a test is about. */
function bare(over: Partial<Brief> = {}): Brief {
  return {
    review_id: 1,
    problem: 'something was wrong',
    options: [],
    problems: [],
    parts: [],
    open_choices: [],
    disagreements: [],
    flow_before: [],
    flow_after: [],
    confirmed: false,
    confirmation_required: true,
    blind_pass_state: 'not_run',
    updated_at: '2026-10-16T00:00:00Z',
    ...over,
  } as Brief
}

function problem(number: number, label: string) {
  return { number, label, was_wrong: `${label} was wrong`, detail_before: [], detail_after: [] }
}

function option(
  key: string,
  over: Partial<Brief['options'][number]> = {},
): Brief['options'][number] {
  return {
    key,
    title: `option ${key}`,
    argument_for: 'for',
    argument_against: 'against',
    chosen: false,
    proposed_by: 'ticket',
    verdicts: [],
    ...over,
  }
}

function part(over: Partial<Brief['parts'][number]> = {}): Brief['parts'][number] {
  return {
    title: 'a part',
    summary: 'what it did',
    fixes: [],
    files: [],
    lines_added: 0,
    lines_removed: 0,
    ...over,
  }
}

describe('the answer line', () => {
  it('names the four facts, in the order the bands are in', () => {
    const facts = answerFacts(fixture(STRUCTURED))
    expect(facts.map(fact => fact.kind)).toEqual(['problems', 'built', 'fixes', 'blind'])
    expect(facts.map(fact => fact.says)).toEqual([
      '3 problems',
      'option C built',
      'fixes all 3',
      'blind pass agrees',
    ])
  })

  it('counts the problems, which is the one fact a problem half alone has earned', () => {
    /*
     * A brief arrives in two writes: the problem half, then everything else. For the minutes
     * in between there is no option, no verdict and no pass — and one fact.
     */
    const facts = answerFacts(bare({ problems: [problem(1, 'one'), problem(2, 'two')] }))
    expect(facts.map(fact => fact.says)).toEqual(['2 problems'])
  })

  it('says nothing at all about a brief that has recorded none of it', () => {
    expect(answerFacts(bare())).toEqual([])
  })

  it('leaves the built option out when the brief names none', () => {
    const facts = answerFacts(bare({
      problems: [problem(1, 'one')],
      options: [option('A'), option('B')],
    }))
    expect(facts.map(fact => fact.kind)).toEqual(['problems'])
  })

  it('reads how far it goes off the built option’s verdicts, not off the parts', () => {
    /*
     * **The distinction the line turns on.** On review #9639 the built option's verdicts are
     * three `fixed` and one `partly` — "fixes 3 of 4" — while the parts between them claim
     * all four problems. A part claiming a problem says the change touched it; a verdict
     * says the approach solves it, and the approach is what the line is about.
     */
    const brief = bare({
      problems: [problem(1, 'one'), problem(2, 'two')],
      options: [option('A', {
        chosen: true,
        verdicts: [
          { problem: 1, verdict: 'fixed', why: 'it does' },
          { problem: 2, verdict: 'partly', why: 'only here' },
        ],
      })],
      parts: [part({ fixes: [1, 2] })],
    })
    expect(fixesOf(brief)).toEqual({ fixed: 1, of: 2 })
    expect(answerFacts(brief).find(fact => fact.kind === 'fixes')?.says).toBe('fixes 1 of 2')
  })

  it('says "all" rather than the same number twice', () => {
    const brief = bare({
      problems: [problem(1, 'one'), problem(2, 'two')],
      options: [option('A', {
        chosen: true,
        verdicts: [
          { problem: 1, verdict: 'fixed', why: 'yes' },
          { problem: 2, verdict: 'fixed', why: 'yes' },
        ],
      })],
    })
    expect(answerFacts(brief).find(fact => fact.kind === 'fixes')?.says).toBe('fixes all 2')
  })

  it('leaves the figure out for an option nobody judged against the problems', () => {
    /*
     * An option with no verdicts is an absence of judgement, and "fixes 0 of 2" is a claim
     * about the change. The two are not the same statement.
     */
    const brief = bare({
      problems: [problem(1, 'one'), problem(2, 'two')],
      options: [option('A', { chosen: true, verdicts: [] })],
    })
    expect(fixesOf(brief)).toBeNull()
    expect(answerFacts(brief).map(fact => fact.kind)).toEqual(['problems', 'built'])
  })

  it('leaves the figure out for a brief that numbers no problems', () => {
    const brief = bare({ options: [option('A', { chosen: true })] })
    expect(fixesOf(brief)).toBeNull()
    expect(answerFacts(brief).map(fact => fact.kind)).toEqual(['built'])
  })

  it('names the option an independent pass would have picked instead', () => {
    const brief = bare({
      problems: [problem(1, 'one')],
      options: [option('A', { chosen: true }), option('D')],
      blind_pass_state: 'ran',
      blind_pass: { given: 'the problem', pick_key: 'D', pick_why: 'cleaner', looked_up: 'nothing', questions: [] },
    })
    expect(answerFacts(brief).find(fact => fact.kind === 'blind')?.says)
      .toBe('blind pass would pick D')
  })

  it('says a pass that ran and recommended nothing did exactly that', () => {
    const brief = bare({
      options: [option('A', { chosen: true })],
      blind_pass_state: 'ran',
      blind_pass: { given: 'the problem', pick_key: null, pick_why: null, looked_up: 'nothing', questions: [] },
    })
    expect(answerFacts(brief).find(fact => fact.kind === 'blind')?.says)
      .toBe('blind pass picked none of them')
  })

  it('says nothing about a pass that never ran', () => {
    /*
     * Not an absence in the record: Review Desk runs no blind pass and no session reported
     * one. A line reporting on a thing that did not happen is worse than a shorter line.
     */
    const brief = bare({
      options: [option('A', { chosen: true })],
      blind_pass_state: 'not_run',
    })
    expect(answerFacts(brief).some(fact => fact.kind === 'blind')).toBe(false)
  })

  it('reads an absent blind state as a pass that never ran', () => {
    /*
     * Every brief recorded before the field existed carries `undefined`, and the sample
     * fixtures are such briefs. `!== 'not_run'` is true of `undefined`, which is how three
     * places on the old page each claimed a pass had run.
     */
    const brief = bare({
      options: [option('A', { chosen: true })],
      blind_pass_state: undefined as unknown as 'not_run',
    })
    expect(answerFacts(brief).some(fact => fact.kind === 'blind')).toBe(false)
  })

  it('ignores a pick the option list does not carry', () => {
    const brief = bare({
      options: [option('A', { chosen: true })],
      blind_pass_state: 'ran',
      blind_pass: { given: 'x', pick_key: 'Z', pick_why: 'why', looked_up: 'nothing', questions: [] },
    })
    expect(answerFacts(brief).find(fact => fact.kind === 'blind')).toBeUndefined()
  })
})

describe('which part fixes which problem', () => {
  const brief = bare({
    problems: [problem(1, 'one'), problem(2, 'two'), problem(3, 'three')],
    parts: [part({ fixes: [2] }), part({ fixes: [1, 2] }), part({ fixes: [] })],
  })

  it('answers the part numbers the rows of band 3 carry', () => {
    expect(partsFixing(brief, 1)).toEqual([2])
    expect(partsFixing(brief, 2)).toEqual([1, 2])
  })

  it('reads one as "part" and more than one as "parts"', () => {
    expect(fixedByLabel(brief, 1)).toBe('part 2')
    expect(fixedByLabel(brief, 2)).toBe('parts 1, 2')
  })

  it('answers nothing for a problem no part claims', () => {
    /* A fact about the change rather than a gap in the record, and the band says so. */
    expect(partsFixing(brief, 3)).toEqual([])
    expect(fixedByLabel(brief, 3)).toBeNull()
  })
})

describe('what the bands head themselves with', () => {
  it('counts every file the parts name, and how many are outside the diff', () => {
    /*
     * `solution.vue`'s own measurement, and the obvious fix is wrong: counting only changed
     * files makes the heading disagree with the column of rows under it, each of which
     * counts claimed files.
     */
    const brief = bare({
      parts: [
        part({
          lines_added: 10,
          lines_removed: 2,
          files: [{ path: 'a.ts', lines_added: 10, lines_removed: 2, in_diff: true }],
        }),
        part({
          lines_added: 0,
          lines_removed: 0,
          files: [{ path: 'b.ts', lines_added: 0, lines_removed: 0, in_diff: false }],
        }),
      ],
    })
    expect(builtHeading(brief)).toBe('2 parts · 2 files (1 not changed) · +10 −2')
  })

  it('says nothing about files outside the diff when there are none', () => {
    const brief = bare({
      parts: [part({
        lines_added: 3,
        lines_removed: 1,
        files: [{ path: 'a.ts', lines_added: 3, lines_removed: 1, in_diff: true }],
      })],
    })
    expect(builtHeading(brief)).toBe('1 part · 1 file · +3 −1')
  })

  it('leaves a nought off a fold’s line rather than promising an empty list', () => {
    expect(foldSummary([
      { count: 2, says: 'findings about no one part' },
      { count: 0, says: 'choices the ticket left open' },
    ])).toBe('2 findings about no one part')
    expect(foldSummary([{ count: 0, says: 'anything' }])).toBeNull()
  })
})

describe('which steps are one page', () => {
  it('is steps 2, 3 and 4, and no others', () => {
    expect(CASE_STEPS).toEqual(['understand', 'alternatives', 'solution_map'])
    expect(isCaseStep('understand')).toBe(true)
    expect(isCaseStep('code_review')).toBe(false)
    expect(isCaseStep('lint')).toBe(false)
  })

  it('lands steps 3 and 4 at their own band, and step 2 at the top', () => {
    /*
     * Step 2 carries no fragment on purpose: it is the page, and a reader arriving at the
     * review should meet the headline and the answer line rather than be scrolled past
     * them.
     */
    expect(BAND_OF_STEP.understand).toBeUndefined()
    expect(BAND_OF_STEP.alternatives).toBe('what-was-chosen')
    expect(BAND_OF_STEP.solution_map).toBe('what-was-built')
  })
})

/*
 * **The bottom line is one helper.** DEV-1325's preview pane and DEV-1326's Overview both
 * draw it, so it is tested here once: the brief's own headline, then `answerFacts` — nothing
 * written for the occasion, and nothing drawn for a brief that has earned nothing.
 */
describe('the bottom line', () => {
  it('is the brief’s headline and the answer line’s facts, unchanged', () => {
    const brief = fixture(STRUCTURED)
    const line = bottomLine(brief)!
    expect(line.headline).toBe(brief.headline)
    expect(line.facts).toEqual(answerFacts(brief))
  })

  it('keeps the facts a brief has earned while its headline is unwritten', () => {
    const line = bottomLine(bare({ problems: [problem(1, 'one'), problem(2, 'two')] }))!
    expect(line.headline).toBeNull()
    expect(line.facts.map(fact => fact.says)).toEqual(['2 problems'])
  })

  it('is nothing at all for no brief, or a brief with nothing in it', () => {
    expect(bottomLine(null)).toBeNull()
    expect(bottomLine(undefined)).toBeNull()
    expect(bottomLine(bare())).toBeNull()
    expect(bottomLine(bare({ headline: '   ' }))).toBeNull()
  })
})

/* --------------------------------- DEV-1327: S3's bands ---------------------------------- */

describe('the Understanding tab\'s bands', () => {
  it('keeps every id a link lands on: the redirects\' two bands and Overview\'s two', () => {
    const ids = CASE_BANDS.map(band => band.id)
    expect(ids).toEqual([
      'what-was-wrong', 'ticket-against-what-was-built', 'what-was-chosen', 'what-was-built', 'not-verified',
    ])
    expect(ids).toContain(BAND_OF_STEP.alternatives)
    expect(ids).toContain(BAND_OF_STEP.solution_map)
  })

  it('heads them in S3\'s words, and draws no Taken as true the record cannot hold', () => {
    expect(bandLabel('what-was-wrong')).toBe('What changes')
    expect(bandLabel('what-was-chosen')).toBe('Approach')
    expect(CASE_BANDS.map(band => band.label)).not.toContain('Taken as true')
  })
})

describe('the Approach heading\'s figures', () => {
  it('says the built option of how many, then the blind pass in the answer line\'s words', () => {
    const brief = fixture(STRUCTURED)
    const blind = answerFacts(brief).find(fact => fact.kind === 'blind')
    const meta = approachMeta(brief)!
    expect(meta).toMatch(/^option [A-Z] of \d+/)
    if (blind) expect(meta.endsWith(blind.says)).toBe(true)
  })

  it('says nothing when there are no options', () => {
    expect(approachMeta(bare())).toBeNull()
  })
})

describe('a criterion against what was built', () => {
  const criterion = (over: Partial<AcceptanceCriterion>): AcceptanceCriterion => ({
    position: 1, text: 'Scheduled exports use the schedule\'s own tenant', status: 'met', ...over,
  } as AcceptanceCriterion)

  it('reads met as yes, not met as no with its finding, and the third as not in this PR', () => {
    /* The finding's key is the contract's; a criterion without one names no finding here. */
    expect(criterionObserved(criterion({ status: 'not_met', finding_seq: 9 })).finding).toBeNull()
    expect(criterionObserved(criterion({}))).toEqual({ mark: 'met', says: 'yes', finding: null })
    expect(criterionObserved(criterion({ status: 'not_met', finding_seq: 9, finding_key: 'F9' })))
      .toEqual({ mark: 'not_met', says: 'no, see F9', finding: 'F9' })
    expect(criterionObserved(criterion({ status: 'not_in_this_pr' })).says).toBe('not in this PR')
  })

  it('points at the file and line, else the note, else nothing', () => {
    expect(criterionWhere(criterion({ file: 'app/Export.php', line: 61 }))).toBe('app/Export.php:61')
    expect(criterionWhere(criterion({ file: 'app/Export.php' }))).toBe('app/Export.php')
    expect(criterionWhere(criterion({ note: 'Follows in ABC-240' }))).toBe('Follows in ABC-240')
    expect(criterionWhere(criterion({}))).toBeNull()
  })
})

describe('what was not verified', () => {
  const layers = (state: ReviewLayerState) => [{ name: 'code_review' as const, state }]

  it('is the session\'s own words when it wrote them', () => {
    expect(notVerified('The log reader.', layers('done'))).toEqual({ says: 'The log reader.', mark: 'written' })
  })

  it('says what an empty field means, by each state the code review can be in', () => {
    expect(notVerified(null, layers('done')).says).toBe('The review records nothing it left unchecked.')
    expect(notVerified(null, layers('done')).mark).toBe('none_recorded')
    expect(notVerified(null, layers('waiting_on_you')).mark).toBe('none_recorded')
    expect(notVerified('  ', layers('running'))).toEqual({ says: 'Writing now.', mark: 'writing' })
    expect(notVerified(undefined, layers('pending'))).toEqual({
      says: 'Not started. Listed once the checks finish.', mark: 'not_started',
    })
    expect(notVerified(null, layers('failed'))).toMatchObject({ mark: 'not_started' })
    expect(notVerified(null, layers('failed')).says).toMatch(/^The code review failed/)
    expect(notVerified(null, layers('skipped'))).toMatchObject({ mark: 'none_recorded' })
    expect(notVerified(null, layers('skipped')).says).toMatch(/^The code review was skipped/)
  })

  it('is Overview\'s answer in every state the code review can be in, not only the fixtures\' three', () => {
    const review = loadSource().reviews.find(one => one.review.id === STRUCTURED)!
    const states: ReviewLayerState[] = ['pending', 'running', 'done', 'waiting_on_you', 'failed', 'skipped']
    for (const state of states) {
      const detail = {
        ...review,
        not_checked: null,
        layers: review.layers.map(layer => layer.name === 'code_review' ? { ...layer, state } : layer),
      }
      const asked = fiveQuestions(detail as never).find(question => question.asks === 'What wasn\'t checked?')!
      const said = notVerified(null, detail.layers)
      expect(asked.answer, state).toBe(said.says)
      expect(asked.mark, state).toBe(said.mark)
    }
  })

  it('is the answer Overview gives to What wasn\'t checked?, word for word', () => {
    for (const review of loadSource().reviews) {
      const asked = fiveQuestions(review as never).find(question => question.asks === 'What wasn\'t checked?')!
      const said = notVerified(review.not_checked, review.layers)
      expect(asked.answer, `review ${review.review.id}`).toBe(said.says)
      expect(asked.mark, `review ${review.review.id}`).toBe(said.mark)
    }
  })
})
