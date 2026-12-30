<script setup lang="ts">
import type { EvidenceDocument } from '~/types/desk'
import type { ChangedFiles } from '~/utils/evidence'
import type { FlowCard } from '~/utils/evidenceCase'

/**
 * **Workflows, as driven** — every flow the evidence run drove, with its screens. DEV-1552,
 * S21. Patrick called the workflows with their screens "hugely important": the review's
 * reading of a change says what it should do, and this is what it did when someone ran it.
 *
 * One card per flow, in the run's order: its label and title, who drove it, and its status
 * with the criteria its screens prove and the run's open findings on it. Then its steps as a
 * strip of thumbnails, each captioned with its evidence id and step, each opening the run's
 * page at that id.
 *
 * **A not-met flow is washed red and its failing screen is outlined**: the last screen a
 * not-met row of that flow cites. A card draws the last attempt of the flow's last run —
 * `standingItems` carries the rule — because a run keeps every attempt, and five attempts at
 * one flow drawn side by side would read as five steps.
 *
 * **In sample mode a thumbnail is its caption**, in a box the size of the picture: there is
 * no run on this machine to draw from, and a broken image says less than the words.
 */
const { reviewId, run, document, changed, page = null } = defineProps<{
  reviewId: number
  /** The run the document is, for its files' addresses. */
  run: number
  document: EvidenceDocument
  /** What the run's answer says of its files. */
  changed: ChangedFiles
  page?: string | null
}>()

const desk = useReviewDesk()
const cards = computed(() => flowCards(document))

const meta = computed(() => {
  const screens = cards.value.reduce((sum, card) => sum + card.shots.length, 0)
  return `${count(cards.value.length, 'flow')} · ${count(screens, 'screen')}`
})

/** "met · AC-1 · F2": the status, the criteria and the findings, as S21's pill reads. */
function pill(card: FlowCard): string {
  return [card.says, ...card.criteria, ...card.findings].filter(Boolean).join(' · ')
}

/** Images that would not load: drawn as their caption, as in sample mode. */
const broken = ref(new Set<string>())
</script>

<template>
  <section
    id="workflows-as-driven"
    class="band"
    data-testid="workflows"
  >
    <CaseBandHead
      :heading="bandLabel('workflows-as-driven')"
      :meta="meta"
    />

    <article
      v-for="card in cards"
      :key="card.id"
      class="flow"
      :class="{ 'flow--not-met': card.status === 'not_met' }"
      data-testid="flow-card"
    >
      <header class="head">
        <h3 class="title">
          <span class="rd-mono label">{{ card.label }}</span>
          {{ card.title }}
        </h3>
        <span
          v-if="pill(card)"
          class="pill"
          :class="`pill--${card.status ?? 'none'}`"
        >{{ pill(card) }}</span>
      </header>
      <p
        v-if="card.actor"
        class="rd-note actor"
      >
        {{ card.actor }}
      </p>

      <ol
        v-if="card.shots.length"
        class="strip"
      >
        <li
          v-for="shot in card.shots"
          :key="shot.id"
          class="shot"
          :class="{ 'shot--failing': shot.failing }"
          :data-failing="shot.failing || undefined"
          data-testid="flow-shot"
        >
          <component
            :is="evidenceHref(page, shot.id) ? 'a' : 'div'"
            class="frame"
            :href="evidenceHref(page, shot.id) ?? undefined"
            :target="evidenceHref(page, shot.id) ? '_blank' : undefined"
            :rel="evidenceHref(page, shot.id) ? 'noopener' : undefined"
            :aria-label="`${shot.id}: ${shot.caption}`"
          >
            <img
              v-if="desk.evidenceFile(reviewId, run, shot.path) && !broken.has(shot.id)"
              class="picture"
              :class="{ 'picture--close-up': shot.closeUp }"
              :src="desk.evidenceFile(reviewId, run, shot.path)!"
              alt=""
              loading="lazy"
              @error="broken = new Set([...broken, shot.id])"
            >
            <span
              v-else
              class="stand-in"
            >{{ shot.caption }}</span>
          </component>
          <p class="caption">
            <span class="rd-mono id">{{ shot.id }}</span>
            <span>
              <template v-if="shot.step != null">{{ shot.step }} · </template>
              <template v-if="shot.closeUp">Close-up · </template>{{ shot.caption }}
            </span>
          </p>
          <p
            v-if="!broken.has(shot.id) && pictureNote(shot.original, changed)"
            class="changed"
            data-testid="shot-changed"
          >
            {{ pictureNote(shot.original, changed) }}
          </p>
        </li>
      </ol>
      <p
        v-else
        class="rd-note"
      >
        No screens: this flow was driven without a browser.
      </p>
    </article>

    <p class="rd-note foot">
      The last attempt of each flow's last run. Any screen opens on the evidence page at its id.
    </p>
  </section>
</template>

<style scoped>
.band {
  display: flex;
  flex-direction: column;
  gap: 14px;
  min-width: 0;
}

.flow {
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-width: 0;
  padding: 14px 16px 16px;
  border: 1px solid var(--rd-line);
  border-radius: var(--rd-radius);
  background: var(--rd-surface);
}

.flow--not-met {
  border-color: var(--rd-wrong);
  background: var(--rd-wrong-wash);
}

.head {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: 6px 12px;
}

.title {
  margin: 0;
  font-size: var(--rd-type-body);
  font-weight: 600;
}

.label {
  margin-right: 6px;
  color: var(--rd-ink-muted);
  font-weight: 400;
}

.actor {
  margin: -6px 0 0;
}

.pill {
  padding: 2px 10px;
  border: 1px solid currentcolor;
  border-radius: var(--rd-radius-pill);
  font-size: var(--rd-type-meta);
  white-space: nowrap;
}

.pill--met {
  color: var(--rd-accent);
}

.pill--not_met {
  color: var(--rd-wrong);
}

.pill--diverges,
.pill--partial,
.pill--not_run,
.pill--none {
  color: var(--rd-ink-muted);
}

/* Four across in a wide band, two on a phone; never a sideways scroll. */
.strip {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
  gap: 10px;
  margin: 0;
  padding: 0;
  list-style: none;
}

.shot {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
}

.frame {
  display: block;
  aspect-ratio: 16 / 10;
  overflow: hidden;
  border: 1px solid var(--rd-line-strong);
  border-radius: var(--rd-radius-xs);
  background: var(--rd-surface);
}

a.frame:hover {
  border-color: var(--rd-accent);
}

.shot--failing .frame {
  border: 2px solid var(--rd-wrong);
}

.picture {
  display: block;
  width: 100%;
  height: 100%;
  object-fit: cover;
  object-position: top left;
}

/*
 * A close-up is a crop of one element, often a single table row far wider than it is tall.
 * Shown whole it is a hairline; filled from its left edge it shows where the row starts,
 * which is what its caption names.
 */
.picture--close-up {
  object-position: left center;
}

.stand-in {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 100%;
  padding: 8px;
  font-size: var(--rd-type-meta);
  color: var(--rd-ink-muted);
  text-align: center;
}

.caption {
  display: flex;
  gap: 6px;
  margin: 0;
  font-size: var(--rd-type-meta);
  color: var(--rd-ink-dim);
  overflow-wrap: anywhere;
}

.changed {
  margin: 0;
  font-size: var(--rd-type-meta);
  color: var(--rd-warn-ink);
}

.id {
  flex: none;
  color: var(--rd-ink-muted);
}

.foot {
  margin: 0;
}

@media (max-width: 560px) {
  .strip {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}
</style>
