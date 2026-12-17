<script setup lang="ts">
import type { EvidenceDocument } from '~/types/desk'

/**
 * **Spec against ticket** — what the ticket lost or added on its way from the spec. DEV-1552,
 * S21. The evidence run traces each ticket criterion back to the spec it came from, and
 * writes a note wherever the two part: dropped, mistranslated, decided otherwise, beyond the
 * ticket, or the ticket's alone.
 *
 * One row per such note, as the run wrote it: its kind, the ids it joins (the spec's on the
 * left, the ticket's and the work's on the right, `—` for a side that names none), and its
 * line, then what shows it on screen when the run names that. **A `consistent` note draws no row**: it records the absence of a drift.
 */
const { document, page = null } = defineProps<{
  document: EvidenceDocument
  /** The run's published page, which each id links into. */
  page?: string | null
}>()

const drifts = computed(() => specDrifts(document))

const meta = computed(() => drifts.value.length
  ? `${count(drifts.value.length, 'drift')} · where the ticket lost or added to what the spec meant`
  : null)
</script>

<template>
  <section
    id="spec-against-ticket"
    class="band"
    data-testid="spec-against-ticket"
  >
    <CaseBandHead
      :heading="bandLabel('spec-against-ticket')"
      :meta="meta"
    />

    <p
      v-if="!drifts.length"
      class="rd-note none"
    >
      The run found the ticket faithful to the spec: no drift.
    </p>

    <ul
      v-else
      class="drifts"
    >
      <li
        v-for="(drift, index) in drifts"
        :key="index"
        class="drift"
        data-testid="spec-drift"
      >
        <span class="kind">{{ drift.says }}</span>
        <span class="rd-mono joins">{{ drift.joins }}</span>
        <span class="text">{{ drift.text }}</span>
        <EvidenceIds
          v-if="drift.ids.length"
          class="proof"
          :ids="drift.ids"
          :page="page"
        />
      </li>
    </ul>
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

.drifts {
  display: flex;
  flex-direction: column;
  margin: 0;
  padding: 0;
  border: 1px solid var(--rd-line);
  border-radius: var(--rd-radius);
  background: var(--rd-surface);
  list-style: none;
}

/* S21: the kind marked in red at the left, the ids, then the line. One column on a phone. */
.drift {
  display: grid;
  grid-template-columns: 150px minmax(0, 160px) minmax(0, 1fr) auto;
  gap: 6px 16px;
  align-items: baseline;
  padding: 12px 16px;
  border-top: 1px solid var(--rd-line);
}

.drift:first-child {
  border-top: 0;
}

.kind {
  padding-left: 8px;
  border-left: 2px solid var(--rd-wrong);
  color: var(--rd-wrong);
  font-size: var(--rd-type-ui);
  font-weight: 500;
}

.joins {
  font-size: var(--rd-type-meta);
  color: var(--rd-ink-dim);
  overflow-wrap: anywhere;
}

.text {
  max-width: var(--rd-measure);
  color: var(--rd-ink-dim);
}

@media (max-width: 700px) {
  .drift {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
