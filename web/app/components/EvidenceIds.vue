<script setup lang="ts">
/**
 * **Evidence ids as the run's page addresses them**: `E-12`, each a link to `<page>#E-12`,
 * which opens that item with what cites it. Plain text when the run named no page. 44px tall
 * at a phone's width, where each one is something to press.
 */
const { ids, page } = defineProps<{
  ids: readonly string[]
  page: string | null | undefined
}>()
</script>

<template>
  <span class="ids">
    <template
      v-for="id in ids"
      :key="id"
    >
      <a
        v-if="evidenceHref(page, id)"
        class="id"
        :href="evidenceHref(page, id)!"
        target="_blank"
        rel="noopener"
      >{{ id }}</a>
      <span
        v-else
        class="id"
      >{{ id }}</span>
    </template>
  </span>
</template>

<style scoped>
.ids {
  display: inline-flex;
  flex-wrap: wrap;
  gap: 4px;
}

.id {
  display: inline-flex;
  align-items: center;
  min-height: 24px;
  padding: 0 6px;
  border: 1px solid var(--rd-line-strong);
  border-radius: var(--rd-radius);
  font-family: var(--rd-font-mono);
  font-size: var(--rd-type-meta);
  color: var(--rd-ink);
  text-decoration: none;
  white-space: nowrap;
}

a.id:hover {
  border-color: var(--rd-accent);
  color: var(--rd-accent);
}

@media (max-width: 700px) {
  .id {
    min-height: 44px;
  }
}
</style>
