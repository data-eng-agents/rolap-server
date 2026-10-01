<script setup lang="ts">
import { computed } from 'vue'
import { Handle, Position } from '@vue-flow/core'
import type { FlowNodeData } from '@/lib/xmla/cube-graph-adapter'

const props = defineProps<{ data: FlowNodeData & { showMeasures?: boolean } }>()

const isFact = computed(() => !!props.data.factTable)
const measures = computed(() => props.data.showMeasures === false ? [] : (props.data.measures ?? []))
const levels = computed(() => props.data.levels ?? [])
</script>

<template>
  <div
    class="min-w-[220px] max-w-[260px] rounded-lg border bg-card text-card-foreground shadow-sm"
    :class="isFact ? 'border-primary/60 ring-1 ring-primary/30' : 'border-border'"
  >
    <Handle v-if="isFact" type="source" :position="Position.Right" />
    <Handle v-else type="target" :position="Position.Left" />

    <div
      class="px-3 py-2 border-b flex items-center gap-2"
      :class="isFact ? 'bg-primary/10' : 'bg-muted/50'"
    >
      <span
        class="h-2 w-2 rounded-full shrink-0"
        :class="isFact ? 'bg-primary' : 'bg-muted-foreground'"
      />
      <span class="text-sm font-semibold truncate">{{ data.label }}</span>
    </div>

    <div class="px-3 py-2 space-y-1">
      <div v-if="isFact" class="text-[11px] text-muted-foreground font-mono truncate">
        {{ data.factTable }}
      </div>
      <div v-else class="text-[11px] text-muted-foreground font-mono truncate">
        {{ data.table || data.ref || '—' }}
      </div>

      <template v-if="isFact">
        <div
          v-for="m in measures"
          :key="m.name"
          class="flex items-start justify-between gap-2 text-[11px]"
        >
          <span class="truncate" :class="{ 'italic text-muted-foreground': m.calculated }">
            {{ m.name }}
          </span>
          <span class="text-muted-foreground shrink-0">{{ m.aggregation }}</span>
        </div>
        <div v-if="measures.length === 0" class="text-[11px] text-muted-foreground">
          no measures
        </div>
      </template>

      <template v-else>
        <div
          v-for="l in levels.slice(0, 4)"
          :key="l.name"
          class="flex items-center justify-between gap-2 text-[11px]"
        >
          <span class="truncate text-muted-foreground">└ {{ l.name }}</span>
          <span class="text-muted-foreground/70 font-mono shrink-0">{{ l.column }}</span>
        </div>
        <div v-if="levels.length > 4" class="text-[11px] text-muted-foreground">
          +{{ levels.length - 4 }} more levels
        </div>
        <div v-if="levels.length === 0" class="text-[11px] text-muted-foreground">
          no levels
        </div>
      </template>
    </div>

    <div
      v-if="!isFact && data.join"
      class="px-3 py-1.5 border-t text-[10px] text-muted-foreground font-mono truncate"
    >
      {{ data.join.factColumn }} → {{ data.join.dimColumn }}
    </div>
  </div>
</template>
