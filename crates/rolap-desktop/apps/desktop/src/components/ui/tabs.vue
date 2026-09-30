<script setup lang="ts">
import { TabsRoot as Tabs } from 'reka-ui'

interface TabsProps {
  value?: string
  defaultValue?: string
  'onUpdate:value'?: (v: string) => void
}
const props = defineProps<TabsProps>()
const emit = defineEmits<{ 'update:value': [value: string] }>()
</script>

<template>
  <Tabs
    v-if="props.value !== undefined"
    :modelValue="props.value"
    @update:modelValue="emit('update:value', $event)"
    :defaultValue="props.defaultValue"
  >
    <slot />
  </Tabs>
  <Tabs v-else :defaultValue="props.defaultValue">
    <slot />
  </Tabs>
</template>