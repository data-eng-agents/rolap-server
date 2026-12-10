<script setup lang="ts">
import { computed } from 'vue'
import { Handle, Position } from '@vue-flow/core'
import { Box, Database, GitBranch, Layers, ShieldCheck } from '@lucide/vue'
import type { DesignerNode } from '@/lib/visualDesigner'

const props = defineProps<{
  data: DesignerNode & { selected?: boolean }
}>()

const headerTone = computed(() => {
  switch (props.data.kind) {
    case 'fact':
      return 'bg-primary/10 border-primary/40'
    case 'snowflake':
      return 'bg-accent/60 border-border'
    case 'aggregate':
      return 'bg-success/10 border-success/40'
    default:
      return 'bg-muted/60 border-border'
  }
})

const cardBorder = computed(() => {
  if (props.data.selected) return 'border-primary ring-2 ring-primary/30'
  if (props.data.kind === 'fact') return 'border-primary/60'
  if (props.data.kind === 'aggregate') return 'border-success/60'
  return 'border-border'
})

const kindLabel = computed(() => {
  switch (props.data.kind) {
    case 'fact':
      return props.data.finalRequired ? 'FACT · FINAL' : 'FACT'
    case 'snowflake':
      return 'SNOWFLAKE'
    case 'aggregate':
      return 'MV ROLLUP'
    default:
      return props.data.dimension?.bridge ? 'M:M BRIDGE' : 'DIMENSION'
  }
})
</script>

<template>
  <div
    class="min-w-[210px] max-w-[250px] rounded-lg border bg-card text-card-foreground shadow-sm transition-colors"
    :class="cardBorder"
  >
    <Handle type="target" :position="Position.Left" />
    <Handle type="source" :position="Position.Right" />

    <div class="flex items-center justify-between gap-2 border-b px-2.5 py-1.5" :class="headerTone">
      <div class="flex min-w-0 items-center gap-1.5">
        <Box v-if="data.kind === 'fact'" class="h-3.5 w-3.5 shrink-0 text-primary" />
        <Layers v-else-if="data.kind === 'aggregate'" class="h-3.5 w-3.5 shrink-0 text-success" />
        <GitBranch v-else-if="data.kind === 'snowflake'" class="h-3.5 w-3.5 shrink-0 text-foreground" />
        <Database v-else class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        <span class="truncate text-xs font-semibold">{{ data.label }}</span>
      </div>
      <span class="shrink-0 font-mono text-[10px] font-medium text-muted-foreground">
        {{ kindLabel }}
      </span>
    </div>

    <div class="space-y-1 px-2.5 py-2 text-[11px]">
      <div class="truncate font-mono text-muted-foreground" :title="data.subtitle">
        {{ data.subtitle }}
      </div>

      <template v-if="data.kind === 'fact'">
        <div class="flex items-center justify-between text-muted-foreground">
          <span>Deduplication</span>
          <span class="inline-flex items-center gap-1 font-mono text-[10px] text-foreground">
            <ShieldCheck v-if="data.finalRequired" class="h-3 w-3 text-primary" />
            {{ data.finalRequired ? 'FINAL enabled' : 'Standard' }}
          </span>
        </div>
      </template>

      <template v-else-if="data.dimension">
        <div
          v-for="lvl in (data.dimension.hierarchies[0]?.levels ?? []).slice(0, 3)"
          :key="lvl.name"
          class="flex items-center justify-between gap-2"
        >
          <span class="truncate text-muted-foreground">{{ lvl.name }}</span>
          <span class="shrink-0 font-mono text-[10px] text-muted-foreground">{{ lvl.column }}</span>
        </div>
        <div
          v-if="(data.dimension.hierarchies[0]?.levels?.length ?? 0) === 0"
          class="text-[10px] italic text-muted-foreground"
        >
          No levels defined
        </div>
      </template>

      <template v-else-if="data.aggregateTable">
        <div class="truncate text-[10px] text-muted-foreground">
          Grain: {{ data.aggregateTable.grain_dimensions.join(', ') || 'none' }}
        </div>
        <div class="truncate text-[10px] text-muted-foreground">
          Measures: {{ data.aggregateTable.measures.join(', ') || 'none' }}
        </div>
      </template>
    </div>
  </div>
</template>
