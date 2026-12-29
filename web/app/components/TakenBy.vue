<script setup lang="ts">
import type { ReviewDetail } from '~/types/desk'
import type { DeskNotice } from '~/utils/format'

/**
 * Which dispatcher has this review, and the developer's way to release it -- DEV-2002.
 *
 * Draws nothing on a review that nobody took, so a desk whose dispatcher takes none looks as
 * it did. **Nothing frees a review by itself**, so when the Mac that has it is switched off,
 * this is the way out. It asks once more first: a session that is still at work there is not
 * stopped, and another dispatcher may then start a second one.
 */
const props = defineProps<{ detail: ReviewDetail }>()

const desk = useReviewDesk()
const taken = computed(() => props.detail.taken ?? null)
const mayNot = useNoSignOff()
/* The desk's last answer, which is asked for more often than the review. */
const refused = computed(() => (mayNot.value === undefined ? props.detail.release_refused : mayNot.value))

/**
 * The taking the developer was asked about. When the page is read again and another one is
 * drawn, the question is gone rather than about somebody else.
 */
const askedAbout = ref<number | null>(null)
const asking = computed(() => taken.value != null && askedAbout.value === taken.value.id)

/** The dispatcher: its Allele workspace, or its session when it works outside Allele. */
const dispatcher = computed(() => {
  const { project, workspace, session } = taken.value ?? {}
  return workspace ? [project, workspace].filter(Boolean).join('/') : session
})

const working = ref(false)
const said = ref<DeskNotice | null>(null)

async function release() {
  if (working.value || taken.value == null) return
  working.value = true
  const result = await desk.releaseReview(props.detail.review.id, taken.value.id)
  working.value = false
  askedAbout.value = null
  said.value = noticeFor(result)
}
</script>

<template>
  <div
    v-if="taken || said"
    class="taken"
    data-testid="taken-by"
  >
    <div
      v-if="taken"
      class="line"
    >
      <span>
        <strong>Taken on {{ taken.mac_name }}</strong>
        · {{ sinceLabel(taken.taken_at) }}
      </span>
      <span
        class="who"
        title="The dispatcher that took it"
      >{{ dispatcher }}</span>
      <DeskButton
        v-if="!asking && !refused"
        kind="secondary"
        @click="askedAbout = taken.id; said = null"
      >
        Release it
      </DeskButton>
    </div>

    <p
      v-if="taken && refused"
      class="refused rd-note rd-measure"
    >
      {{ refused }}
    </p>

    <div
      v-if="taken && asking && !refused"
      class="ask"
      role="group"
      aria-label="Release this review"
    >
      <p class="rd-note rd-measure">
        Another dispatcher can then take it and start a session. A session
        already started on {{ taken.mac_name }} is not stopped.
      </p>
      <DeskButton
        kind="primary"
        :working="working"
        working-label="Releasing"
        @click="release()"
      >
        Release review {{ detail.review.id }}
      </DeskButton>
      <DeskButton
        kind="quiet"
        :disabled="working"
        @click="askedAbout = null"
      >
        Leave it taken
      </DeskButton>
    </div>

    <DeskNotice
      v-if="said"
      :tone="said.tone"
    >
      {{ said.text }}
    </DeskNotice>
  </div>
</template>

<style scoped>
.taken {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

/* The session strip's line, which it stands under. */
.line {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px 12px;
  padding: 10px 16px;
  border-radius: var(--rd-radius-control);
  background: var(--rd-ground);
  color: var(--rd-ink-dim);
  font-size: 14px;
  line-height: 1.4;
  overflow-wrap: anywhere;
}

.line strong {
  color: var(--rd-ink);
  font-weight: 600;
}

.who {
  font-family: var(--rd-font-mono);
  font-size: 12.5px;
}

.refused {
  margin: 0;
  padding: 0 16px;
}

.ask {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 0 16px;
}

.ask p {
  flex-basis: 100%;
  margin: 0;
}
</style>
