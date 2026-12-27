<script setup lang="ts">
/**
 * Whether this browser is signed in, in Drafting Desk's words and look (DEV-1941): under the
 * wordmark, and in the bar under 700px. **Nothing while the server has not answered.**
 *
 * *Not signed in* is pressed to read how to sign in, because a tooltip is not there on a phone.
 */
import { howToSignIn } from '~/utils/signInLink'

const state = useSignInState()
const route = useRoute()
const noteId = useId()

const open = ref(false)
const root = ref<HTMLElement | null>(null)
const button = ref<HTMLButtonElement | null>(null)

const how = computed(() => howToSignIn(state.value?.app ?? false))

/* Signing in, or losing the answer, takes the note away; it does not come back by itself. */
watch(() => state.value?.developer, () => {
  open.value = false
})

/*
 * One missed answer takes the button away for a moment. The keyboard finds it where it was,
 * unless anything was pressed meanwhile: somebody reading has the focus nowhere, too.
 */
let held = false
watch(state, () => {
  held ||= button.value != null && document.activeElement === button.value
}, { flush: 'pre' })
watch(state, (now) => {
  if (!now) return
  if (held && document.activeElement === document.body) button.value?.focus()
  held = false
}, { flush: 'post' })
watch(() => route.path, () => {
  open.value = false
})

function onKey(event: KeyboardEvent) {
  held = false
  if (event.key !== 'Escape' || !open.value) return
  open.value = false
  button.value?.focus()
}
function onPress(event: Event) {
  held = false
  if (!root.value?.contains(event.target as Node)) open.value = false
}
onMounted(() => {
  window.addEventListener('keydown', onKey)
  window.addEventListener('pointerdown', onPress)
})
onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKey)
  window.removeEventListener('pointerdown', onPress)
})
</script>

<template>
  <div
    ref="root"
    class="who"
    data-testid="sign-in-tag"
  >
    <span
      v-if="state?.developer"
      class="tag tag--in"
      title="You can confirm, decide and approve"
    >Signed in</span>
    <template v-else-if="state">
      <button
        ref="button"
        type="button"
        class="press"
        :aria-expanded="open"
        :aria-controls="open ? noteId : undefined"
        @click="open = !open"
      >
        <span class="tag tag--out">Not signed in</span>
      </button>
      <p
        v-if="open"
        :id="noteId"
        class="how"
      >
        <TickedText :text="how" />
      </p>
    </template>
    <!-- Its place is kept, so the sidebar does not jump when the answer comes. -->
    <span
      v-else
      class="tag tag--none"
      aria-hidden="true"
    />
  </div>
</template>

<style scoped>
.who {
  display: contents;
}

.tag {
  flex: none;
  padding: 3px 7px;
  font: 500 var(--rd-type-label)/16px var(--rd-font-mono);
  letter-spacing: 0.06em;
  text-transform: uppercase;
  white-space: nowrap;
  border-radius: var(--rd-radius-xs);
}

.tag--in {
  color: var(--rd-accent-dark);
  background: var(--rd-accent-wash);
}

.tag--none {
  width: 90px;
  height: 22px;
}

.tag--out {
  color: var(--rd-nit-ink);
  background: var(--rd-nit-wash);
}

/* As tall to press as every control. The room above and below it is not drawn, nor taken. */
.press {
  display: inline-flex;
  flex: none;
  align-items: center;
  min-height: var(--rd-control-min);
  margin: -11px 0;
  padding: 0;
  background: none;
  border: 0;
  cursor: pointer;
}

.press:hover .tag--out {
  color: var(--rd-ink);
}

.press:focus-visible {
  outline: none;
}

.press:focus-visible .tag--out {
  outline: 3px solid var(--rd-focus-ring);
  outline-offset: 2px;
}

.how {
  margin: 0;
  color: var(--rd-ink-dim);
  font-size: var(--rd-type-ui);
  line-height: 1.45;
}

/* Under the phone's bar, over the page. The bar keeps its height without a tag. */
@media (max-width: 699px) {
  .tag--none {
    display: none;
  }

  .how {
    position: absolute;
    top: calc(100% + 8px);
    left: 12px;
    right: 12px;
    padding: 10px 14px;
    background: var(--rd-surface);
    border: 1px solid var(--rd-line);
    border-radius: var(--rd-radius-sm);
    box-shadow: var(--rd-lift-raised);
  }
}
</style>
