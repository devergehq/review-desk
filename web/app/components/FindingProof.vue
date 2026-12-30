<script setup lang="ts">
import type { EvidenceDocument } from '~/types/desk'
import type { ChangedFiles } from '~/utils/evidence'

/**
 * **From the evidence run**, under a finding's code — DEV-1553, S22 and S22b.
 *
 * What the finding's ids are, drawn: each cited screenshot framed, with the line the run wrote
 * about what it showed; each request, query, log or command as the record the run kept; the
 * rest as ids. Over them, *Comes from*: the matrix rows, ticket criteria and spec drifts the
 * finding rests on, so it reads back to the requirement it breaks (`findingOrigins`). *Open
 * E-n* goes to the run's page at the first cited id.
 *
 * **A file that will not load reads *File no longer on this machine*** and keeps its link. A
 * run's files are copied beside the store when it is recorded, but one that was not there then,
 * or a run from before copies were made, can be a missing picture. It is never a broken page. In
 * sample mode there is no file at all, and the caption stands in for it.
 */
const { reviewId, run, document, changed, ids, words = null, page = null } = defineProps<{
  reviewId: number
  run: number
  document: EvidenceDocument
  /** What the run's answer says of its files. */
  changed: ChangedFiles
  ids: readonly string[]
  /** The finding's own words, where it may name the run finding it restates (`run F-3`). */
  words?: string | null
  page?: string | null
}>()

const desk = useReviewDesk()
const proof = computed(() => findingProof(document, ids))
const origins = computed(() => findingOrigins(document, ids, words))
const first = computed(() => ids[0] ?? null)
const missing = ref(new Set<string>())

const KIND_WORDS: Record<string, string> = {
  video: 'recording',
  file: 'file',
  screenshot: 'screenshot',
}
</script>

<template>
  <div
    class="from-run"
    data-testid="finding-proof"
  >
    <div class="head">
      <span class="rd-rubric">From the evidence run</span>
      <a
        v-if="first && evidenceHref(page, first)"
        class="open"
        data-testid="finding-proof-open"
        :href="evidenceHref(page, first)!"
        target="_blank"
        rel="noopener"
      >Open {{ first }}&nbsp;↗</a>
    </div>

    <!--
      **Where it comes from, first.** Patrick reads a review from the requirements and their
      proof back to the problem; this is that line, run the other way, from the finding.
    -->
    <dl
      v-if="origins.length"
      class="origins"
      data-testid="finding-origins"
    >
      <dt class="origins-label">
        Comes from
      </dt>
      <dd
        v-for="origin in origins"
        :key="`${origin.kind}-${origin.id}`"
        class="origin"
        :class="`origin--${origin.kind}`"
      >
        <span class="origin-id rd-mono">
          <a
            v-if="origin.anchor && evidenceHref(page, origin.anchor)"
            :href="evidenceHref(page, origin.anchor)!"
            target="_blank"
            rel="noopener"
          >{{ origin.id }}</a>
          <template v-else>{{ origin.id }}</template>
        </span>
        <span
          class="origin-says"
          :class="{ 'origin-says--wrong': ['no', 'differs', 'Mistranslated', 'Dropped'].includes(origin.says) }"
        >{{ origin.says }}</span>
        <span class="origin-text">{{ origin.text }}</span>
      </dd>
    </dl>

    <figure
      v-for="shot in proof.shots"
      :key="shot.id"
      class="shot"
      data-testid="finding-shot"
    >
      <div class="frame">
        <p class="bar rd-mono">
          {{ shot.id }} · run {{ shot.run }} · {{ shot.closeUp ? 'close-up' : 'screen' }}
        </p>
        <!-- The picture opens at full size: a whole screen in this pane is a thumbnail. -->
        <a
          v-if="desk.evidenceFile(reviewId, run, shot.path) && !missing.has(shot.id)"
          class="picture-link"
          :href="desk.evidenceFile(reviewId, run, shot.path)!"
          target="_blank"
          rel="noopener"
        ><img
          class="picture"
          :class="{ 'picture--close-up': shot.closeUp }"
          :src="desk.evidenceFile(reviewId, run, shot.path)!"
          :alt="shot.caption"
          loading="lazy"
          @error="missing = new Set([...missing, shot.id])"
        ></a>
        <p
          v-else
          class="stand-in"
          data-testid="finding-shot-missing"
        >
          {{ missing.has(shot.id) ? 'File no longer on this machine' : shot.caption }}
        </p>
      </div>
      <figcaption class="caption">
        <span class="caption-title">{{ shot.caption }}</span>
        <span
          v-if="!missing.has(shot.id) && pictureNote(shot.original, changed)"
          class="changed"
          data-testid="shot-changed"
        >{{ pictureNote(shot.original, changed) }}</span>
        <span
          v-if="shot.observed"
          class="observed"
        >{{ shot.observed }}</span>
      </figcaption>
    </figure>

    <!-- S22b: a record the run kept, as a dark card. -->
    <div
      v-for="record in proof.records"
      :key="record.id"
      class="record"
      data-testid="finding-record"
    >
      <p class="record-head">
        <a
          v-if="evidenceHref(page, record.id)"
          class="record-id rd-mono"
          :href="evidenceHref(page, record.id)!"
          target="_blank"
          rel="noopener"
        >{{ record.id }}</a>
        <span
          v-else
          class="record-id rd-mono"
        >{{ record.id }}</span>
        <span class="record-label">{{ record.label }}</span>
      </p>
      <div
        v-if="record.table"
        class="record-scroll"
      >
        <table class="record-table rd-mono">
          <thead>
            <tr>
              <th
                v-for="column in record.table.columns"
                :key="column"
              >
                {{ column }}
              </th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="(row, at) in record.table.rows"
              :key="at"
            >
              <td
                v-for="(cell, column) in row"
                :key="column"
              >
                {{ cell }}
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <pre
        v-if="record.lines.length"
        class="record-lines"
      >{{ record.lines.join('\n') }}</pre>
      <p
        v-if="record.cut"
        class="record-cut"
      >
        {{ count(record.cut, 'more line') }} on the run's page
      </p>
    </div>

    <p
      v-if="proof.others.length"
      class="others"
    >
      <span class="rd-note">Also cited</span>
      <template
        v-for="other in proof.others"
        :key="other.id"
      >
        <EvidenceIds
          :ids="[other.id]"
          :page="page"
        />
        <span class="rd-note">{{ other.kind ? KIND_WORDS[other.kind] ?? other.kind : 'not in this run' }}</span>
      </template>
    </p>
  </div>
</template>

<style scoped>
.from-run {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 12px;
}

.open {
  color: var(--rd-accent);
  font-size: 13px;
  font-weight: 600;
  text-decoration: none;
  white-space: nowrap;
}

.open:hover {
  text-decoration: underline;
}

.origins {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin: 0;
  padding: 10px 12px;
  border: 1px solid var(--rd-line);
  border-radius: var(--rd-radius-sm);
  font-size: 13px;
  line-height: 1.45;
}

.origins-label {
  color: var(--rd-ink-muted);
  font-size: 12px;
}

.origin {
  display: flex;
  flex-wrap: wrap;
  gap: 0 8px;
  margin: 0;
}

.origin-id {
  color: var(--rd-ink);
  white-space: nowrap;
}

.origin-id a {
  color: inherit;
}

.origin-says {
  color: var(--rd-ink-muted);
  white-space: nowrap;
}

.origin-says--wrong {
  color: var(--rd-wrong);
}

.origin-text {
  flex-basis: 100%;
  min-width: 0;
  color: var(--rd-ink-dim);
}

.shot {
  margin: 0;
}

.frame {
  overflow: hidden;
  border: 2px solid var(--rd-wrong);
  border-radius: var(--rd-radius-sm);
  background: var(--rd-surface);
}

.bar {
  margin: 0;
  padding: 4px 10px;
  border-bottom: 1px solid var(--rd-line);
  color: var(--rd-ink-faint);
  font-size: 11px;
}

.picture-link {
  display: block;
  cursor: zoom-in;
}

.picture {
  display: block;
  width: 100%;
  height: auto;
}

.picture--close-up {
  width: auto;
  max-width: 100%;
}

.stand-in {
  margin: 0;
  padding: 28px 16px;
  color: var(--rd-ink-muted);
  font-size: 13px;
  text-align: center;
}

.caption {
  display: flex;
  flex-direction: column;
  gap: 2px;
  margin-top: 6px;
  font-size: 13px;
  line-height: 1.45;
}

.caption-title {
  color: var(--rd-ink-dim);
  font-weight: 600;
}

.changed {
  color: var(--rd-warn-ink);
}

.observed {
  color: var(--rd-wrong);
}

.record {
  overflow: hidden;
  padding: 10px 12px;
  border-radius: var(--rd-radius-control);
  background: var(--rd-ink);
  color: #f3f5f4;
}

.record-head {
  display: flex;
  align-items: baseline;
  gap: 8px;
  margin: 0 0 8px;
  font-size: 12px;
}

.record-id {
  flex: none;
  padding: 1px 6px;
  border: 1px solid #5a626b;
  border-radius: var(--rd-radius-key);
  color: #f3f5f4;
  font-size: 11.5px;
  text-decoration: none;
}

.record-label {
  min-width: 0;
  color: #c4cacf;
  overflow-wrap: anywhere;
}

.record-scroll {
  overflow-x: auto;
}

.record-table {
  border-collapse: collapse;
  font-size: 12px;
  white-space: nowrap;
}

.record-table th {
  padding: 2px 16px 4px 0;
  color: #c4cacf;
  font-weight: 400;
  text-align: left;
}

.record-table td {
  padding: 2px 16px 2px 0;
  color: #f2a48f;
}

.record-lines {
  margin: 0;
  color: #f2a48f;
  font-family: var(--rd-font-mono);
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.record-cut {
  margin: 6px 0 0;
  color: #8a9199;
  font-size: 12px;
}

.others {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px 8px;
  margin: 0;
}

@media (width <= 700px) {
  .open {
    display: inline-flex;
    align-items: center;
    min-height: 44px;
  }
}
</style>
