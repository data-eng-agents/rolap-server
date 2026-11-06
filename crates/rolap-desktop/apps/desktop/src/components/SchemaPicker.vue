<script setup lang="ts">
import { computed } from 'vue'
import { Check, ChevronDown, FileText } from '@lucide/vue'
import {
  DropdownMenuRoot as DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
} from 'reka-ui'
import { BreadcrumbPage } from '@/components/ui/breadcrumb'

/**
 * The active schema file, shown in the breadcrumb trail as a picker.
 *
 * The requirement was that clicking "Schema" shows which schema is actually
 * active, and that a user with several registered schemas can pick one. Schema
 * Studio already lists every file in its left sidebar, but the active one was
 * only identifiable by a yellow dirty dot, and nothing at the top of the page
 * named it - so on arrival you could not tell which of the registered schemas
 * you were editing.
 *
 * `select` is emitted rather than the component mutating the store itself, so
 * the page keeps ownership of the switch (it has to handle the unsaved-changes
 * prompt and discard/switch ordering).
 */
const props = defineProps<{
  /** The registered schema files, as `{ path, name, kind }`. */
  files: Array<{ path: string; name: string; kind?: string }>
  /** Path of the schema currently open. */
  activePath: string | null
  /** The open file has unsaved edits; picking another needs a confirmation. */
  dirty?: boolean
}>()

const emit = defineEmits<{ (e: 'select', path: string): void }>()

const activeName = computed(
  () => props.files.find((f) => f.path === props.activePath)?.name ?? 'No schema selected',
)

const activePathValue = computed(
  () => props.files.find((f) => f.path === props.activePath)?.path ?? '',
)

const others = computed(() => props.files.filter((f) => f.path !== props.activePath))
</script>

<template>
  <DropdownMenu>
    <DropdownMenuTrigger as-child>
      <button
        type="button"
        class="hover:bg-accent flex max-w-[22rem] items-center gap-1.5 rounded-sm px-1.5 py-0.5 text-sm transition-colors"
        :aria-label="`Active schema: ${activeName}. Change schema`"
        data-testid="schema-picker"
      >
        <FileText class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        <BreadcrumbPage class="min-w-0 truncate" :title="activePathValue || activeName">
          {{ activeName }}
        </BreadcrumbPage>
        <span
          v-if="dirty"
          class="shrink-0 rounded-sm bg-warning/10 px-1 text-[10px] font-medium text-warning dark:text-warning-foreground"
          >unsaved</span
        >
        <ChevronDown class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      </button>
    </DropdownMenuTrigger>

    <DropdownMenuContent align="start" class="w-80">
      <DropdownMenuItem
        v-for="file in files"
        :key="file.path"
        :data-selected="file.path === activePath || undefined"
        :title="file.path"
        @select="emit('select', file.path)"
      >
        <Check
          class="h-3.5 w-3.5 shrink-0"
          :class="file.path === activePath ? 'opacity-100' : 'opacity-0'"
        />
        <span class="min-w-0 flex-1 truncate">{{ file.name }}</span>
        <span class="ml-2 shrink-0 text-[10px] uppercase text-muted-foreground">{{ file.kind }}</span>
      </DropdownMenuItem>

      <p v-if="!files.length" class="px-2 py-1.5 text-xs text-muted-foreground">
        No schema files registered.
      </p>
      <p v-else-if="!others.length" class="px-2 py-1.5 text-xs text-muted-foreground">
        Only one schema registered.
      </p>
    </DropdownMenuContent>
  </DropdownMenu>
</template>