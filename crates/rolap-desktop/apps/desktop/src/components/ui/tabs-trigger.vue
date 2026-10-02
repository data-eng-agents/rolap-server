<script setup lang="ts">
import { TabsTrigger } from 'reka-ui'

/**
 * reka-ui's TabsTrigger requires `value`; the wrapper never declared it, so the
 * component was passed an argument object missing a required prop and the tab
 * buttons could not select a panel. Declaring it here also keeps `value` out of
 * $attrs, where it was being forwarded blind.
 */
const props = defineProps<{ value: string | number; disabled?: boolean }>()
</script>

<template>
  <TabsTrigger
    :value="props.value"
    :disabled="props.disabled"
    class="inline-flex items-center justify-center whitespace-nowrap rounded-sm px-3 py-1.5 text-sm font-medium transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow-sm"
    v-bind="$attrs"
    :class="$attrs.class"
  >
    <slot />
  </TabsTrigger>
</template>