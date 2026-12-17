<script setup lang="ts">
import type { EvidenceDocument, Finding, ReviewEvidence } from '~/types/desk'

/**
 * **From the evidence run**, the band under Overview's bottom line — DEV-1551, S20 and S23.
 *
 * What the change did when it was run: the run and the commit it read, the verdict's headline,
 * four figures, the evidence ids this review's findings cite, and the page. The figures are the
 * run's counted row, so they are drawn at once; their second lines and the footnote come from
 * the document and are drawn when it arrives. **A stale run keeps its band**, with an amber
 * banner above it saying what moved, and its figures go grey: they describe an earlier commit.
 *
 * A review with no run draws nothing here — not an empty band.
 */
const props = defineProps<{
  evidence: ReviewEvidence | null | undefined
  findings: readonly Pick<Finding, 'evidence_ids'>[]
  head: string
  document?: EvidenceDocument | null
}>()

const band = computed(() => evidenceBand(props.evidence, props.findings, props.document))
const banner = computed(() => staleBanner(props.evidence, props.head))
</script>

<template>
  <div
    v-if="band"
    class="evidence"
  >
    <section
      v-if="banner"
      class="stale"
      role="status"
      data-testid="evidence-stale"
    >
      <h2 class="stale-title">
        <span
          class="stale-mark"
          aria-hidden="true"
        >!</span>
        {{ banner.title }}
      </h2>
      <p class="stale-says">
        {{ banner.says }}
      </p>
      <p class="stale-rerun">
        {{ banner.rerun }}
      </p>
    </section>

    <section
      class="band"
      :class="{ 'band--stale': band.stale }"
      data-testid="evidence-band"
      aria-labelledby="evidence-heading"
    >
      <header class="head">
        <h2
          id="evidence-heading"
          class="rd-rubric"
        >
          {{ band.heading }}
        </h2>
        <a
          v-if="band.page"
          class="page"
          :href="band.page"
          target="_blank"
          rel="noopener noreferrer"
        >Open the evidence page&nbsp;<span aria-hidden="true">↗</span></a>
      </header>

      <p class="headline">
        {{ band.headline }}
      </p>

      <dl class="cells">
        <div
          v-for="cell in band.cells"
          :key="cell.label"
          class="cell"
        >
          <dt class="figure">
            {{ cell.figure }}
          </dt>
          <dd class="label">
            {{ cell.label }}
            <span
              v-if="cell.sub"
              class="sub"
            >{{ cell.sub }}</span>
          </dd>
        </div>
      </dl>

      <p
        v-if="band.cited.length || band.footnote"
        class="foot"
      >
        <template v-if="band.cited.length">
          <span class="foot-label">Cited in this review</span>
          <template
            v-for="id in band.cited"
            :key="id"
          >
            <a
              v-if="evidenceHref(band.page, id)"
              class="id"
              :href="evidenceHref(band.page, id)!"
              target="_blank"
              rel="noopener noreferrer"
            >{{ id }}</a>
            <span
              v-else
              class="id"
            >{{ id }}</span>
          </template>
        </template>
        <span
          v-if="band.footnote"
          class="foot-note"
        >{{ band.footnote }}</span>
      </p>
    </section>
  </div>
</template>

<style scoped>
.evidence {
  display: flex;
  flex-direction: column;
  gap: 20px;
  margin-top: 20px;
}

.stale {
  padding: 16px 20px;
  border: 1px solid var(--rd-warn-line);
  border-radius: var(--rd-radius-card);
  background: var(--rd-warn-wash);
  color: var(--rd-warn-ink);
}

.stale-title {
  display: flex;
  align-items: center;
  gap: 10px;
  margin: 0;
  font-size: var(--rd-type-lead);
  font-weight: 600;
}

.stale-mark {
  display: inline-grid;
  place-items: center;
  width: 18px;
  height: 18px;
  border: 1.5px solid currentcolor;
  border-radius: 50%;
  font-size: var(--rd-type-meta);
  font-weight: 700;
}

.stale-says,
.stale-rerun {
  max-width: var(--rd-measure);
  margin: 8px 0 0;
  font-size: var(--rd-type-body);
}

.stale-rerun {
  font-size: var(--rd-type-ui);
}

.band {
  padding: 22px 24px;
  border: 1px solid var(--rd-line);
  border-radius: var(--rd-radius-card);
  background: var(--rd-surface);
}

.head {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px 16px;
}

.page {
  display: inline-flex;
  align-items: center;
  min-height: 44px;
  font-size: var(--rd-type-body);
  font-weight: 600;
  color: var(--rd-accent);
  text-decoration: none;
}

.page:hover {
  text-decoration: underline;
}

.headline {
  max-width: var(--rd-measure-recorded);
  margin: 6px 0 0;
  font-size: var(--rd-type-lead);
  line-height: 1.45;
  color: var(--rd-ink);
}

.cells {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
  gap: 16px;
  margin: 18px 0 0;
}

.cell {
  min-width: 0;
}

.figure {
  font-size: var(--rd-type-title);
  font-weight: 600;
  color: var(--rd-ink);
}

.band--stale .figure {
  color: var(--rd-ink-muted);
}

.label {
  margin: 4px 0 0;
  font-size: var(--rd-type-body);
  color: var(--rd-ink-dim);
}

.sub {
  display: block;
  font-size: var(--rd-type-ui);
  color: var(--rd-ink-muted);
  overflow-wrap: anywhere;
}

.foot {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px 8px;
  margin: 18px 0 0;
  padding-top: 14px;
  border-top: 1px solid var(--rd-line);
  font-size: var(--rd-type-ui);
  color: var(--rd-ink-muted);
}

.foot-note {
  flex-basis: 100%;
}

.id {
  display: inline-flex;
  align-items: center;
  min-height: 28px;
  padding: 0 8px;
  border: 1px solid var(--rd-line-strong);
  border-radius: var(--rd-radius);
  font-family: var(--rd-font-mono);
  font-size: var(--rd-type-meta);
  color: var(--rd-ink);
  text-decoration: none;
}

a.id:hover {
  border-color: var(--rd-accent);
  color: var(--rd-accent);
}

@media (width <= 700px) {
  .band {
    padding: 18px;
  }

  .cells {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .id {
    min-height: 44px;
  }
}
</style>
