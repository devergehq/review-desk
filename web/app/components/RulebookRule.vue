<script setup lang="ts">
import type { RulebookRule } from '~/types/desk'

/**
 * One rule from the rulebook: what it says, what it prevents, where it applies, and whether
 * it is earning its place.
 *
 * There is no key and no button. A rulebook rule is decided on the rulebook's own page, so
 * drawing Promote here would be a control that does nothing.
 */
const props = defineProps<{ rule: RulebookRule }>()

const where = computed(() => {
  const scope = props.rule.scope === 'everywhere' ? 'Everywhere' : `Only ${props.rule.scope}`
  return `${scope} · ${props.rule.stages.join(', ')}`
})

const used = computed(() => {
  const { evidence, applied, hindered } = props.rule
  return `${count(evidence, 'piece', 'pieces')} of evidence · applied ${count(applied, 'time')} `
    + `· got in the way ${count(hindered, 'time')}`
})
</script>

<template>
  <div class="rule">
    <h3 class="rd-display-statement">
      <span class="key rd-mono rd-meta">{{ rule.key }}</span>{{ rule.statement }}
    </h3>
    <div class="rd-measure">
      <strong>Prevents.</strong> {{ rule.prevents }}
    </div>
    <p class="rd-meta facts">
      {{ where }}
    </p>
    <p class="rd-meta facts">
      {{ used }}
    </p>
  </div>
</template>

<style scoped>
.rule {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 24px 0;
  border-bottom: 1px solid var(--rd-line);
}

.key {
  margin-right: 10px;
}

strong {
  font-weight: 600;
}

.facts {
  margin: 0;
}
</style>
