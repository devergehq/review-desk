<script setup lang="ts">
import type { DraftHistory } from '~/types/desk'

/**
 * What the draft was before, newest first, and the way back to it — DEV-1776.
 *
 * The draft that is there now is not in the list. Each version opens to its text, because a
 * date alone does not say which one to bring back.
 */
const props = defineProps<{
  history: DraftHistory
  /** Nothing comes back into a draft that is signed off or posted. */
  settled: boolean
  /** Unsaved typing in the editor, which bringing a version back would mix up. */
  unsaved: boolean
  working: boolean
}>()

const emit = defineEmits<{ bringBack: [version: number] }>()
const mayNot = useNoSignOff()

const earlier = computed(() => props.history.versions.slice(0, -1).reverse())
/* Drawn once opened, and kept: twenty versions are twenty bodies to render otherwise. */
const opened = reactive(new Set<number>())

/** Open the list and go there, for the line above the draft that names it. */
const box = useTemplateRef<HTMLDetailsElement>('box')
function show(): void {
  if (!box.value) return
  box.value.open = true
  /* The heading in the middle, because a long list centred would begin above the screen. */
  const heading = box.value.querySelector('summary')
  if (typeof heading?.scrollIntoView === 'function') heading.scrollIntoView({ block: 'center' })
  heading?.focus({ preventScroll: true })
}
defineExpose({ show })
</script>

<template>
  <details
    v-if="earlier.length > 0"
    id="earlier-versions"
    ref="box"
    class="versions"
  >
    <summary class="rd-label heading">
      Earlier versions · {{ earlier.length }}
    </summary>

    <p
      v-if="settled"
      class="rd-meta help"
    >
      The draft is signed off, so no earlier version can be brought back.
    </p>
    <SignOffWhy v-else-if="mayNot" />
    <p
      v-else-if="unsaved"
      class="rd-meta help"
    >
      Save or discard your changes first. Then you can bring a version back.
    </p>
    <p
      v-else
      class="rd-meta help"
    >
      Bringing a version back keeps the draft you have now in this list. You get the text as it
      was then.
    </p>

    <ol class="list">
      <li
        v-for="one in earlier"
        :key="one.version"
        class="version"
      >
        <div class="what">
          <details @toggle="opened.add(one.version)">
            <summary class="row">
              <span class="number">Version {{ one.version }}</span>
              <span class="rd-meta">{{ versionBy(one) }}</span>
              <span class="rd-meta when">{{ dayAndTime(one.written_at) }}</span>
            </summary>
            <div
              v-if="opened.has(one.version)"
              class="text"
            >
              <MarkdownView :source="one.body" />
              <template v-if="one.comments.length > 0">
                <p class="rd-label">
                  On the code
                </p>
                <div
                  v-for="comment in one.comments"
                  :key="comment.finding_key"
                  class="comment"
                >
                  <p class="comment-title">
                    {{ [comment.finding_key, comment.title].filter(Boolean).join(' · ') }}
                  </p>
                  <MarkdownView :source="comment.text" />
                </div>
              </template>
            </div>
          </details>
          <template v-if="!settled">
            <p
              v-for="note in versionNotes(one)"
              :key="note"
              class="note"
            >
              {{ note }}
            </p>
          </template>
        </div>
        <button
          v-if="!settled && !mayNot"
          type="button"
          class="rd-btn"
          :disabled="unsaved || working"
          :aria-label="`Bring back version ${one.version}`"
          @click="emit('bringBack', one.version)"
        >
          Bring back
        </button>
      </li>
    </ol>
  </details>
</template>

<style scoped>
.versions {
  padding-top: 4px;
}

.heading,
.row {
  min-height: var(--rd-control-min);
  cursor: pointer;
}

.heading {
  display: list-item;
  align-content: center;
}

.heading:focus-visible,
.row:focus-visible {
  outline: 3px solid var(--rd-focus-ring);
  outline-offset: -3px;
}

.help {
  margin: 0 0 6px;
  max-width: var(--rd-measure);
}

.list {
  margin: 0;
  padding: 0;
  list-style: none;
}

.version {
  display: flex;
  gap: 8px 16px;
  align-items: flex-start;
  padding: 6px 0;
  border-bottom: 1px solid var(--rd-line);
}

.what {
  flex: 1 1 auto;
  min-width: 0;
}

.row {
  display: flex;
  flex-wrap: wrap;
  gap: 2px 12px;
  align-items: center;
}

.number {
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.note {
  margin: 2px 0 6px;
  max-width: var(--rd-measure);
}

.when {
  margin-left: auto;
}

.text {
  padding: 8px 0 14px;
  overflow-wrap: anywhere;
}

.comment {
  margin-top: 10px;
  padding-left: 16px;
  border-left: 2px solid var(--rd-rail);
}

.comment-title {
  margin: 0;
  font-weight: 600;
}
</style>
