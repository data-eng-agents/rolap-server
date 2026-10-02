<script setup lang="ts">
import { TabsContent } from 'reka-ui'

/** reka-ui's TabsContent requires `value`; see the note in tabs-trigger.vue. */
const props = defineProps<{ value: string | number; forceMount?: boolean }>()
</script>

<template>
  <TabsContent
    :value="props.value"
    :force-mount="props.forceMount"
    class="mt-2 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2"
    v-bind="$attrs"
    :class="$attrs.class"
  >
    <slot />
  </TabsContent>
</template>