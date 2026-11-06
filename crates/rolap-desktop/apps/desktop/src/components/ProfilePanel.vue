<script setup lang="ts">
import {
  type ProfileCube,
  unavailableWhen,
} from '@/lib/profile'

const props = defineProps<{
  cubes: ProfileCube[]
}>()
</script>

<template>
  <div v-for="cube in cubes" :key="cube.name" class="space-y-4">
    <div class="flex items-center gap-2 border-b pb-1">
      <h2 class="text-sm font-semibold">
        {{ cube.name }}
        <span
          v-if="!cube.available"
          class="ml-1 text-xs text-destructive"
          title="Cube name unavailable"
        >(unavailable)</span>
      </h2>
      <span
        class="ml-auto text-xs text-muted-foreground"
        :title="cube.factTable ? cube.factTable : 'fact table unavailable'"
      >
        {{ unavailableWhen(cube.factTable) }}
      </span>
      <span
        v-if="cube.grain"
        class="ml-2 text-xs text-muted-foreground"
      >grain: {{ cube.grain }}</span>
    </div>

    <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
      <div class="border rounded-lg bg-background overflow-hidden">
        <table class="w-full text-sm">
          <thead>
            <Tr>
              <Th class={`px-3 py-1.5 text-left text-xs font-medium text-muted-foreground`}>Measure</Th>
              <Th class={`px-3 py-1.5 text-left text-xs font-medium text-muted-foreground`}>Column</Th>
              <Th class={`px-3 py-1.5 text-left text-xs font-medium text-muted-foreground`}>Aggregation</Th>
              <Th class={`px-3 py-1.5 text-left text-xs font-medium text-muted-foreground`}>Expression</Th>
            </Tr>
          </thead>
          <Tbody>
            <template v-for="m in cube.measures" :key="m.name">
              <tr
                :key="m.name"
                class="border-b border-transparent hover:bg-muted/50"
              >
                <td class={`px-3 py-1.5 text-sm font-medium`}>
                  {{ m.name }}
                  <span
                    v-if="!m.available"
                    class="ml-1 text-xs text-destructive"
                    title="Measure name unavailable"
                  >(unavailable)</span>
                </td>
                <td class={`px-3 py-1.5 text-sm text-fg-tertiary`}>
                  {{ unavailableWhen(m.column) }}
                </td>
                <td class={`px-3 py-1.5 text-sm text-fg-tertiary`}>
                  {{ unavailableWhen(m.aggregation) }}
                </td>
                <td class={`px-3 py-1.5 text-sm text-fg-tertiary truncate max-w-[200px]`}>
                  {{ unavailableWhen(m.expression) }}
                </td>
              </tr>
            </template>
            <tr v-if="cube.measures.length === 0" class="border-b">
              <td colSpan="4" class={`px-3 py-1.5 text-sm text-xs text-muted-foreground text-center`}>
                No measures
              </td>
            </tr>
          </Tbody>
        </table>
      </div>

      <div class="border rounded-lg bg-background overflow-hidden">
        <table class="w-full text-sm">
          <thead>
            <Tr>
              <Th class={`px-3 py-1.5 text-left text-xs font-medium text-muted-foreground`}>Dimension</Th>
              <Th class={`px-3 py-1.5 text-left text-xs font-medium text-muted-foreground`} colSpan="3">Table</Th>
            </Tr>
          </thead>
          <Tbody>
            <template v-for="d in cube.dimensions" :key="d.name">
              <tr
                :key="d.name"
                class="border-b border-transparent hover:bg-muted/50"
              >
                <td class={`px-3 py-1.5 text-sm font-medium`}>
                  {{ d.name }}
                  <span
                    v-if="!d.available"
                    class="ml-1 text-xs text-destructive"
                    title="Dimension name unavailable"
                  >(unavailable)</span>
                </td>
                <td class={`px-3 py-1.5 text-sm text-fg-tertiary`} colSpan="3">
                  {{ unavailableWhen(d.table) }}
                </td>
              </tr>
              <template v-for="h in d.hierarchies" :key="h.name">
                <tr class="border-b border-transparent">
                  <td class={`px-3 py-1.5 text-sm pl-8`}>
                    {{ h.name }}
                  </td>
                  <td class={`px-3 py-1.5 text-sm text-fg-tertiary`} colSpan="3">
                    {{ h.levels.map((l) => l.name + (l.available ? '' : ' (unavailable)')).join(' › ') }}
                  </td>
                </tr>
                <template v-for="l in h.levels" :key="l.name">
                  <tr class="border-b border-transparent">
                    <td class={`px-3 py-1.5 text-sm pl-12`}>
                      {{ l.name }}
                      <span
                        v-if="!l.available"
                        class="ml-1 text-xs text-destructive"
                        title="Level name unavailable"
                      >(unavailable)</span>
                    </td>
                    <td class={`px-3 py-1.5 text-sm text-fg-tertiary`} colSpan="3">
                      {{ unavailableWhen(l.column) }}
                    </td>
                  </tr>
                </template>
              </template>
            </template>
            <tr v-if="cube.dimensions.length === 0" class="border-b">
              <td colSpan="4" class={`px-3 py-1.5 text-sm text-xs text-muted-foreground text-center`}>
                No dimensions
              </td>
            </tr>
          </Tbody>
        </table>
      </div>
    </div>
  </div>
</template>
