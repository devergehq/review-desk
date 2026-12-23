<script setup lang="ts">
/**
 * What came of a sign-in link: over the page, wherever it is scrolled to, until it is closed
 * or the developer goes somewhere (DEV-1676). And that a restart ended the sign-in, for as long
 * as it is so (DEV-1682): that one is a state, so nothing closes it but signing in again.
 *
 * The outer element is always there, because a screen reader announces what changes inside a
 * status and may miss one that arrives with its words already in it.
 */
const notice = useSignInNotice()
const ended = useSignInEnded()
const route = useRoute()

watch(() => route.path, () => {
  notice.value = null
})
</script>

<template>
  <div
    class="sign-in"
    role="status"
  >
    <div
      v-if="notice"
      class="said"
      :class="{ 'said--problem': notice.problem }"
    >
      <span><TickedText :text="notice.text" /></span>
      <button
        type="button"
        class="rd-btn"
        @click="notice = null"
      >
        Close
      </button>
    </div>
    <div
      v-else-if="ended"
      class="said said--problem said--ended"
    >
      <span><TickedText :text="ended" /></span>
    </div>
  </div>
</template>

<style scoped>
.sign-in {
  position: sticky;
  top: 12px;
  z-index: 3;
}

.said {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  max-width: var(--rd-measure);
  margin-bottom: 16px;
  padding: 8px 8px 8px 14px;
  font-size: 13px;
  font-weight: 500;
  color: var(--rd-ink);
  background: var(--rd-surface);
  border: 1px solid var(--rd-line);
  border-radius: var(--rd-radius-sm);
  box-shadow: var(--rd-lift-raised);
}

.said--problem {
  color: var(--rd-warn-ink);
  background: var(--rd-warn-wash);
}

/* No button to give it height. */
.said--ended {
  padding: 10px 14px;
}

/* Under the phone's bar, which is sticky too. */
@media (max-width: 699px) {
  .sign-in {
    top: calc(var(--rd-control-min) + 17px);
    z-index: 1;
  }

  /* Under the scrim with the rest of the page, while the menu or the sheet is over it. */
  [inert] > .sign-in {
    z-index: 0;
  }
}
</style>
