<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import {
  operatorsFor,
  opRequiresValue,
  opTakesTwoValues,
  opLabel,
  newDraft,
  validate,
  hasDraft,
  apply,
  cancel,
  removeFilter,
  startDraft,
  updateDraft,
  type Filter,
  type FilterState,
} from '@/lib/filter'
const props = defineProps<{
  /** Columns available to filter: [{ name, kind }]. kind maps to FilterKind. */
  columns: Array<{ name: string; kind: 'text' | 'numeric' | 'temporal' | 'boolean' }>
  /** Initially applied filters. */
  applied?: Filter[]
}>()

const emit = defineEmits<{
  /** Fired when the applied set changes (after Apply). Payload: applied filters. */
  change: [filters: Filter[]]
}>()

const state = ref<FilterState>({ applied: props.applied ?? [], draft: null })

watch(
  () => props.applied,
  (applied) => {
    state.value = { ...state.value, applied: applied ?? [] }
  },
)

const kindFor = (name: string) => props.columns.find((c) => c.name === name)?.kind ?? 'text'

const ops = computed(() => (state.value.draft ? operatorsFor(state.value.draft.kind) : []))
const validation = computed(() => (state.value.draft ? validate(state.value.draft) : []))

const canApply = computed(() => hasDraft(state.value.draft) && validation.value.length === 0)

const startNew = () => {
  const col = props.columns[0]
  if (!col) return
  state.value = startDraft(state.value, newDraft(`f-${Date.now()}`, col.name, col.kind))
}

const setDraftCol = (name: string) => {
  if (!state.value.draft) return
  const kind = kindFor(name)
  state.value = updateDraft(state.value, { column: name, kind, op: operatorsFor(kind)[0], value: '' })
}

const setDraftOp = (op: string) => {
  if (!state.value.draft) return
  state.value = updateDraft(state.value, { op: op as any, value: '' })
}

const setDraftValue = (value: string) => {
  if (!state.value.draft) return
  state.value = updateDraft(state.value, { value })
}

const doApply = () => {
  if (!canApply.value) return
  const next = apply(state.value)
  state.value = next
  emit('change', next.applied)
}

const doCancel = () => {
  state.value = cancel(state.value)
}

const doRemove = (id: string) => {
  state.value = removeFilter(state.value, id)
  emit('change', state.value.applied)
}

const chipLabel = (f: Filter) => {
  const parts = [f.column, opLabel(f.op)]
  if (opRequiresValue(f.op) && f.value) parts.push(f.value)
  return parts.join(' · ')
}

onMounted(() => {
  if (!state.value.draft && props.columns.length > 0) startNew()
})

const onKeydown = (e: KeyboardEvent) => {
  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
    e.preventDefault()
    doApply()
  }
  if (e.key === 'Escape') {
    e.preventDefault()
    doCancel()
  }
}

onMounted(() => window.addEventListener('keydown', onKeydown))
onUnmounted(() => window.removeEventListener('keydown', onKeydown))
</script>

<template>
  <div class="space-y-3">
    <!-- Draft editor -->
    <div class="flex flex-col gap-2 p-3 border rounded-lg bg-muted/50">
      <div class="flex flex-wrap items-center gap-2">
        <button
          v-if="!state.draft"
          @click="startNew"
          class="px-2 py-1.5 text-xs rounded border border-input text-muted-foreground hover:bg-accent"
        >
          Add filter
        </button>

        <select
          v-else
          v-model="state.draft!.column"
          @change="(e) => setDraftCol((e.target as any).value)"
          class="h-7 rounded-md border border-input bg-background px-2 text-xs outline-none focus:ring-1 focus:ring-ring"
        >
          <option v-for="c in props.columns" :key="c.name" :value="c.name">{{ c.name }}</option>
        </select>

        <select
          v-if="state.draft"
          v-model="state.draft!.op"
          @change="(e) => setDraftOp((e.target as any).value)"
          class="h-7 rounded-md border border-input bg-background px-2 text-xs outline-none focus:ring-1 focus:ring-ring"
        >
          <option
            v-for="op in ops"
            :key="op"
            :value="op"
          >{{ opLabel(op) }}</option>
        </select>

        <input
          v-if="state.draft && opRequiresValue(state.draft!.op)"
          v-model="state.draft!.value"
          @input="(e) => setDraftValue((e.target as any).value)"
          :placeholder="opTakesTwoValues(state.draft!.op) ? 'v1, v2' : 'value'"
          class="h-7 min-w-[140px] rounded-md border border-input bg-background px-2 text-xs outline-none focus:ring-1 focus:ring-ring"
        />

        <button
          v-if="state.draft"
          @click="doCancel"
          :disabled="!canApply"
          class="px-2 py-1.5 text-xs rounded border border-input text-muted-foreground hover:bg-accent disabled:opacity-50"
        >
          Cancel
        </button>
        <button
          @click="doApply"
          :disabled="!canApply"
          class="px-3 py-1.5 text-xs rounded bg-primary text-primary-foreground hover:bg-primary/90 disabled:opacity-50 disabled:cursor-not-allowed"
        >
          Apply
        </button>
      </div>

      <div v-if="validation.length > 0" class="ml-1 text-[11px] text-destructive">
        {{ validation.join(' · ') }}
      </div>
      <div v-else-if="state.draft && !canApply" class="ml-1 text-[11px] text-muted-foreground">
        Set a column and value to apply.
      </div>
    </div>

    <!-- Applied chips -->
    <div class="flex items-center gap-1 flex-wrap">
      <span class="text-xs font-semibold uppercase tracking-wider text-muted-foreground">Applied:</span>
      <button
        v-for="f in state.applied"
        :key="f.id"
        @click="doRemove(f.id)"
        class="inline-flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs text-fg-tertiary hover:bg-accent"
      >
        <span class="truncate max-w-[200px]">{{ chipLabel(f) }}</span>
        <button
          @click.stop="doRemove(f.id)"
          class="ml-1 p-0.5 rounded hover:bg-destructive/10 text-destructive hover:text-destructive"
          aria-label="Remove filter"
        >
          <span class="h-2.5 w-2.5">✕</span>
        </button>
      </button>
      <span v-if="state.applied.length === 0" class="text-xs text-fg-tertiary italic">none</span>
    </div>
  </div>
</template>
