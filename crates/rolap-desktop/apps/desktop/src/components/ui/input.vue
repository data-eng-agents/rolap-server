<script setup lang="ts">
import { cn } from '@/lib/utils'

/**
 * v-model support was missing: the native input never received `:value` and
 * never emitted `update:modelValue`, so every form using this wrapper silently
 * kept its initial value. The connection dialog filled visually through the DOM
 * in some cases but submitted the stale defaults.
 */
const props = defineProps<{
  modelValue?: string | number | null
  modelModifiers?: { number?: boolean }
}>()

const emit = defineEmits<{
  'update:modelValue': [value: string | number | null]
}>()

function onInput(event: Event) {
  const raw = (event.target as HTMLInputElement).value
  if (props.modelModifiers?.number) {
    emit('update:modelValue', raw === '' ? null : Number(raw))
    return
  }
  emit('update:modelValue', raw)
}
</script>
<template>
  <input
    :value="props.modelValue ?? ''"
    type="text"
    class="flex h-10 w-full rounded-md border border-input bg-background px-3 py-2 text-sm ring-offset-background file:border-0 file:bg-transparent file:text-sm file:font-medium placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50"
    v-bind="$attrs"
    :class="cn($attrs.class)"
    @input="onInput"
  />
</template>