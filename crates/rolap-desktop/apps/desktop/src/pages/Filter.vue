<script setup lang="ts">
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import FilterBuilder from '@/components/FilterBuilder.vue'

const { setBreadcrumbs } = useBreadcrumbs()

setBreadcrumbs([{ label: 'Filters', to: '/filter' }])

const columns = [
  { name: 'Brand', kind: 'text' as const },
  { name: 'Category', kind: 'text' as const },
  { name: 'Unit Sales', kind: 'numeric' as const },
  { name: 'Store Sales', kind: 'numeric' as const },
  { name: 'Date', kind: 'temporal' as const },
  { name: 'Is Active', kind: 'boolean' as const },
]

const onChange = (_filters: any[]) => {
  // Applied filters are reflected in the chips UI; downstream consumers (e.g.
  // the query executor) read the emitted array.
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex items-center justify-between">
      <h1 class="text-lg font-semibold tracking-tight">Filter Builder</h1>
      <p class="text-sm text-muted-foreground">
        Draft vs applied — Apply emits exactly one request; Cancel restores.
      </p>
    </div>

    <FilterBuilder :columns="columns" @change="onChange" />
  </div>
</template>
