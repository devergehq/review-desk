<script setup lang="ts">
import type { AcceptanceCriterion, EvidenceDocument } from '~/types/desk'
import type { CriterionProof } from '~/utils/evidenceCase'
import type { CriterionObserved } from '~/utils/theCase'

/**
 * **Ticket against what was built** — S3's second band. DEV-1327.
 *
 * What the ticket asked for, a row each in the order the session wrote them, and what the
 * review observed about each: *yes*, *no, see F9* with the finding a link, or *not in this
 * PR*. The last column is the one pointer the contract allows a criterion — the file and
 * line that answer for it, or the session's note.
 *
 * **Two of S3's columns are not drawn, because the record does not hold them.** *Claimed*
 * would be what the pull request said it did, and *How* whether the review ran a check or
 * read the code; a criterion carries neither. `criterionObserved` says so where it chooses
 * the words, and the pull request says so under *Departs from the design*.
 *
 * **With an evidence run, S21's *Proof* column** (DEV-1552): each criterion's evidence ids,
 * linked into the run's page, or *not run*; and under *Observed*, what a criterion waits on
 * outside this change. The run's criteria are matched to the review's by position
 * by the run's id where a criterion names one, else by position (`proofForCriteria` says why). Where the review recorded none, the run's own are the rows.
 * S21's *Claimed* and *How* are still not drawn: the run does not hold them either.
 *
 * **A review that recorded no criteria, and has no run, says so**, rather than dropping the band: the rail
 * names it, and a band that vanished on most reviews would read as a page that failed to
 * draw.
 */
const { reviewId, criteria, document = null, page = null } = defineProps<{
  reviewId: number
  criteria: readonly AcceptanceCriterion[]
  /**
   * The review's evidence run, when it has one (DEV-1552, S21). It adds a *Proof* column —
   * each criterion's evidence ids, or *not run* — and says what a criterion waits on. Where
   * the review recorded no criteria, the run's own are the rows, observed by the run: a
   * recorded criterion always wins, so the run's are never drawn beside the review's.
   */
  document?: EvidenceDocument | null
  /** The run's published page, which each evidence id links into. */
  page?: string | null
}>()

interface Row {
  key: string
  text: string
  observed: CriterionObserved | { mark: 'not_run', says: string, finding: null }
  where: string | null
  whereIsFile: boolean
  proof: CriterionProof | null
}

const fromRun = computed(() => !criteria.length && runAcceptance(document).length > 0)

const rows = computed<Row[]>(() => {
  if (fromRun.value) {
    return runAcceptance(document).map((criterion) => {
      const mark = runStatusMark(criterion.status)
      return {
        key: criterion.id,
        text: criterion.text,
        observed: { mark, says: RUN_STATUS_WORDS[criterion.status] ?? criterion.status, finding: null },
        where: criterion.source ?? null,
        whereIsFile: false,
        proof: proofOf(document, criterion),
      } as Row
    })
  }
  const proofs = proofForCriteria(criteria, document)
  return [...criteria]
    .sort((one, other) => one.position - other.position)
    .map(criterion => ({
      key: String(criterion.position),
      text: criterion.text,
      observed: criterionObserved(criterion),
      where: criterionWhere(criterion),
      whereIsFile: !!criterion.file,
      proof: proofs.get(criterion.position) ?? null,
    }))
})

const withProof = computed(() => runAcceptance(document).length > 0)

const meta = computed(() => {
  if (!rows.value.length) return null
  const met = rows.value.filter(row => row.observed.mark === 'met').length
  const by = fromRun.value ? 'met in the evidence run' : 'observed met'
  return `${count(rows.value.length, 'criterion', 'criteria')} · ${met} ${by}`
})

const COLUMNS = computed(() => withProof.value
  ? ['Criterion', 'Observed', 'Proof', 'Where']
  : ['Criterion', 'Observed', 'Where'])

const TEMPLATE = computed(() => withProof.value
  ? 'minmax(0, 1.6fr) minmax(0, 0.8fr) minmax(0, 0.8fr) minmax(0, 0.8fr)'
  : 'minmax(0, 1.6fr) minmax(0, 0.8fr) minmax(0, 1fr)')
</script>

<template>
  <section
    id="ticket-against-what-was-built"
    class="band"
  >
    <CaseBandHead
      :heading="bandLabel('ticket-against-what-was-built')"
      :meta="meta"
    />

    <p
      v-if="!rows.length"
      class="rd-note none"
    >
      The review recorded no criteria from the ticket.
    </p>

    <DeskTable
      v-else
      class="criteria"
      :columns="COLUMNS"
      :template="TEMPLATE"
      label="What the ticket asks for, and what the review observed"
    >
      <tr
        v-for="row in rows"
        :key="row.key"
        role="row"
        class="row"
        :class="{ 'row--not-met': row.observed.mark === 'not_met' }"
      >
        <td
          role="cell"
          class="td td--strong"
          data-label="Criterion"
        >
          <span
            v-if="fromRun"
            class="rd-mono run-id"
          >{{ row.key }}</span>
          <TickedText :text="row.text" />
        </td>
        <td
          role="cell"
          class="td"
          data-label="Observed"
        >
          <!--
            **The flex is on a span inside the cell, never on the cell.** Under 760px
            DeskTable draws each cell's column name as a block `::before`, and a flex cell
            would set that name beside the value instead of above it.
          -->
          <span
            class="observed"
            :class="`observed--${row.observed.mark}`"
          >
            <span
              class="mark"
              aria-hidden="true"
            />
            <NuxtLink
              v-if="row.observed.finding"
              :to="findingPath(reviewId, row.observed.finding)"
            >{{ row.observed.says }}</NuxtLink>
            <template v-else>
              {{ row.observed.says }}
            </template>
          </span>
          <!-- What it waits on, beside the status, which stays what it is. -->
          <span
            v-for="blocker in row.proof?.waitsOn ?? []"
            :key="blocker"
            class="rd-note waits"
          >Waits on {{ blocker }}</span>
        </td>
        <td
          v-if="withProof"
          role="cell"
          class="td"
          data-label="Proof"
          data-testid="criterion-proof"
        >
          <EvidenceIds
            v-if="row.proof?.ids.length"
            :ids="row.proof.ids"
            :page="page"
          />
          <span
            v-else-if="row.proof"
            class="rd-note"
          >not run</span>
          <span
            v-else
            class="rd-note"
          >—</span>
        </td>
        <td
          role="cell"
          class="td where"
          data-label="Where"
        >
          <span
            v-if="row.where"
            :class="{ 'rd-mono': row.whereIsFile }"
          >{{ row.where }}</span>
          <span
            v-else
            class="rd-note"
          >—</span>
        </td>
      </tr>
    </DeskTable>
  </section>
</template>

<style scoped>
.band {
  display: flex;
  flex-direction: column;
  gap: 14px;
  min-width: 0;
}

.none {
  margin: 0;
}

.criteria :deep(.td) {
  min-width: 0;
  overflow-wrap: break-word;
}

.td--strong {
  font-weight: 500;
}

/*
 * **The not-met row is S3's tinted row**: the one a reader is looking for, in the accent's
 * wash rather than in red, because the red is the mark's and the row is only where it is.
 */
.row--not-met {
  background: var(--rd-accent-wash);
}

.observed {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
}

/* A ring drawn, not typed: no glyph from the body font, one shape in three inks. */
.mark {
  flex: none;
  width: 9px;
  height: 9px;
  border: 1.5px solid currentcolor;
  border-radius: var(--rd-radius-pill);
  transform: translateY(1px);
}

.observed--met {
  color: var(--rd-accent);
}

.observed--met .mark {
  background: currentcolor;
}

.observed--not_met {
  color: var(--rd-wrong);
}

.observed--not_met a {
  color: inherit;
}

.observed--not_run {
  color: var(--rd-ink-muted);
}

.run-id {
  margin-right: 6px;
  color: var(--rd-ink-muted);
  font-weight: 400;
}

.waits {
  display: block;
  margin-top: 4px;
}

.observed--not_in_this_pr {
  color: var(--rd-ink-muted);
}
</style>
