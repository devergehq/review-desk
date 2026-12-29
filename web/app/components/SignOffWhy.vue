<script setup lang="ts">
/**
 * **Why this Mac may not sign off, where the button for it would be** -- DEV-2056. Draws nothing
 * on a Mac that may, which is every Mac on its own.
 *
 * It stands once for a group of buttons, and once for a list of rows that each had some. A form that is open already keeps its words and loses
 * only the button that sends them.
 */
const why = useNoSignOff()
</script>

<template>
  <p
    v-if="why"
    class="rd-note rd-measure why"
    data-testid="no-sign-off"
  >
    {{ why }}
  </p>
</template>

<style scoped>
.why {
  margin: 0;
}
</style>
