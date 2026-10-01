<script setup lang="ts">
import { Check, ChevronDown } from '@lucide/vue'
import {
  SelectRoot as Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectItem,
} from 'reka-ui'

/**
 * Thin wrapper over reka-ui's Select, matching the app-wide contract:
 * `:model-value`, `:options` and `@update:model-value`.
 *
 * Deliberately NOT used: a nested SelectTrigger for the chevron (reka-ui
 * already renders one, and nesting two breaks its internal parentNode lookup
 * into an infinite scheduler loop) and SelectGroup/SelectLabel per option
 * (those are for group headers, not one group per row).
 */
interface SelectOption {
  value: string
  label: string
  disabled?: boolean
  /** Optional lucide component, rendered before the label. */
  icon?: unknown
}

const props = withDefaults(
  defineProps<{
    modelValue?: string | null
    options?: SelectOption[]
    placeholder?: string
    disabled?: boolean
  }>(),
  { modelValue: undefined, options: () => [], placeholder: 'Select…', disabled: false },
)

const emit = defineEmits<{ 'update:modelValue': [value: string] }>()

defineOptions({ inheritAttrs: false })

// reka-ui emits `string | null` (null when cleared); callers only ever set a
// real option value, so map null back to the empty string rather than leaking it.
const onUpdate = (value: string | null) => emit('update:modelValue', value ?? '')
</script>

<template>
  <Select
    :model-value="props.modelValue"
    :disabled="props.disabled"
    @update:model-value="onUpdate"
  >
    <SelectTrigger :class="$attrs.class ?? 'w-[180px]'" :aria-label="placeholder">
      <SelectValue :placeholder="props.placeholder" />
      <ChevronDown class="ml-auto h-4 w-4 shrink-0 opacity-50" />
    </SelectTrigger>

    <SelectContent>
      <SelectItem
        v-for="opt in props.options"
        :key="opt.value"
        :value="opt.value"
        :disabled="opt.disabled"
        class="relative flex cursor-default select-none items-center rounded-sm py-1.5 pl-8 pr-2 text-sm outline-none focus:bg-accent focus:text-accent-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-50"
      >
        <span class="absolute left-2 flex h-3.5 w-3.5 items-center justify-center">
          <Check v-if="props.modelValue === opt.value" class="h-4 w-4" />
        </span>
        <component :is="opt.icon" v-if="opt.icon" class="mr-1.5 h-3.5 w-3.5 shrink-0 opacity-70" />
        <span class="truncate">{{ opt.label }}</span>
      </SelectItem>
    </SelectContent>
  </Select>
</template>