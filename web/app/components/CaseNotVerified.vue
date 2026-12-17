<script setup lang="ts">
import type { EvidenceDocument, ReviewLayer } from '~/types/desk'

/**
 * **Not verified** — what the review did not look at. S3's last band, DEV-1327.
 *
 * The review's own `not_checked`, in the session's words, which Findings also draws beside
 * its list. Here as well because Overview's *What wasn't checked?* links to this tab, as S2
 * does, and a link has to land on the answer. When the field is empty the band says what
 * the empty field means — `notVerified` chooses those words — rather than disappearing,
 * because an absent section reads as *nothing was missed*.
 *
 * **One item, not S3's list of titled items**: `not_checked` is one piece of text, and
 * splitting it into a title and a reason would be writing what the session did not.
 */
const { notChecked, layers, document = null } = defineProps<{
  notChecked: string | null | undefined
  layers: readonly Pick<ReviewLayer, 'name' | 'state'>[]
  /**
   * The review's evidence run (DEV-1552, S21): what it did not reach — criteria and rows it
   * marked *not run*, then its plan's own list — under the review's words, marked as the
   * run's so neither is read as the other's.
   */
  document?: EvidenceDocument | null
}>()

const fromRun = computed(() => runNotVerified(document))

const said = computed(() => notVerified(notChecked, layers))

/** Whether these are the session's own words, drawn as recorded text. */
const written = computed(() => !!notChecked?.trim())
</script>

<template>
  <section
    id="not-verified"
    class="band"
  >
    <CaseBandHead :heading="bandLabel('not-verified')" />
    <p
      class="said"
      :class="written ? 'rd-recorded' : 'rd-note'"
    >
      <TickedText
        v-if="written"
        :text="said.says"
      />
      <template v-else>
        {{ said.says }}
      </template>
    </p>

    <div
      v-if="fromRun.length"
      class="run"
      data-testid="not-verified-run"
    >
      <p class="rd-rubric">
        From the evidence run
      </p>
      <ul class="lines">
        <li
          v-for="(line, index) in fromRun"
          :key="line.id ?? `plan-${index}`"
          class="line"
        >
          <span class="title">
            <span
              v-if="line.id"
              class="rd-mono id"
            >{{ line.id }}</span>
            {{ line.title }}
          </span>
          <span
            v-if="line.why"
            class="rd-note why"
          >{{ line.why }}</span>
        </li>
      </ul>
    </div>
  </section>
</template>

<style scoped>
.band {
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-width: 0;
}

.run {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.lines {
  display: flex;
  flex-direction: column;
  margin: 0;
  padding: 0;
  list-style: none;
}

.line {
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-width: var(--rd-measure);
  padding: 10px 0;
  border-bottom: 1px solid var(--rd-line);
}

.title {
  font-weight: 500;
}

.id {
  margin-right: 6px;
  color: var(--rd-ink-muted);
  font-weight: 400;
}

.said {
  margin: 0;
  padding: 0 0 14px;
  border-bottom: 1px solid var(--rd-line);
}
</style>
