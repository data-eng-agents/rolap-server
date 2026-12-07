<script setup lang="ts">
import {
  DialogContent,
  DialogDescription,
  DialogOverlay,
  DialogPortal,
  DialogRoot,
  DialogTitle,
} from 'reka-ui'
import CubeWizardWorkspace from '@/components/CubeWizardWorkspace.vue'

const props = defineProps<{
  open: boolean
  initialDatasource?: string
}>()

const emit = defineEmits<{
  'update:open': [open: boolean]
  created: [payload: { path: string; cubeName: string; deployed: boolean; content: string }]
}>()

const handleCreated = (payload: {
  path: string
  cubeName: string
  deployed: boolean
  content: string
}) => {
  emit('created', payload)
  emit('update:open', false)
}
</script>

<template>
  <DialogRoot :open="props.open" @update:open="emit('update:open', $event)">
    <DialogPortal>
      <DialogOverlay
        class="fixed inset-0 z-50 bg-black/70 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0"
      />
      <DialogContent
        data-testid="cube-wizard"
        class="fixed left-1/2 top-1/2 z-50 flex h-[88vh] w-[95vw] max-w-6xl -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-lg border border-border bg-background shadow-lg outline-none"
      >
        <DialogTitle class="sr-only">Cube Creation Wizard</DialogTitle>
        <DialogDescription class="sr-only">
          Browse live database tables, columns, and sample rows while defining measures, dimensions, and joins for a new semantic cube.
        </DialogDescription>
        <CubeWizardWorkspace
          :active="props.open"
          :initial-datasource="props.initialDatasource"
          show-close
          @close="emit('update:open', false)"
          @created="handleCreated"
        />
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>
