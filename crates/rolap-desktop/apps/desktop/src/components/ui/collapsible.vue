<script setup lang="ts">
import { CollapsibleRoot, CollapsibleContent } from 'reka-ui'

const props = defineProps<{
  open?: boolean
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
}>()
</script>

<template>
  <CollapsibleRoot :open="props.open" @update:open="emit('update:open', $event)">
    <slot />
    <CollapsibleContent v-if="props.open">
      <slot name="content" />
    </CollapsibleContent>
  </CollapsibleRoot>
</template>