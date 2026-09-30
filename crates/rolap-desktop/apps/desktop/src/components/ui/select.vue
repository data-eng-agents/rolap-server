<script setup lang="ts">
import { ChevronDown, ChevronUp, Check } from '@lucide/vue'
import { SelectRoot as Select, SelectTrigger, SelectValue, SelectContent, SelectItem, SelectGroup, SelectLabel, SelectSeparator, SelectScrollUpButton, SelectScrollDownButton } from 'reka-ui'

interface SelectProps {
  value?: string
  placeholder?: string
  options?: Array<{ value: string; label: string; disabled?: boolean }>
  'onUpdate:value'?: (value: string) => void
}
const props = defineProps<SelectProps>()
const emit = defineEmits<{ 'update:value': [value: string] }>()
</script>

<template>
  <Select :modelValue="props.value" @update:modelValue="emit('update:value', $event)">
    <SelectTrigger class="w-[180px]">
      <SelectValue :placeholder="props.placeholder" />
      <SelectTrigger :icons="[h(ChevronDown), h(ChevronUp)]" />
    </SelectTrigger>
    <SelectContent :position="['bottom', 'left']">
      <SelectScrollUpButton><ChevronUp class="h-4 w-4" /></SelectScrollUpButton>
      <SelectGroup v-for="opt in props.options" :key="opt.value">
        <SelectLabel>{{ opt.label }}</SelectLabel>
        <SelectItem :value="opt.value" :disabled="opt.disabled">
          <Check class="h-4 w-4" /><span>{{ opt.label }}</span>
        </SelectItem>
      </SelectGroup>
      <SelectSeparator />
      <SelectScrollDownButton><ChevronDown class="h-4 w-4" /></SelectScrollDownButton>
    </SelectContent>
  </Select>
</template>