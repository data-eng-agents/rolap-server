<script setup lang="ts">
import { X } from '@lucide/vue'
import { DialogRoot as Dialog, DialogPortal, DialogOverlay, DialogContent, DialogTitle, DialogDescription, DialogClose } from 'reka-ui'

interface DialogProps {
  open?: boolean
  /**
   * Accessible name for the dialog.
   *
   * This used to exist only as a `title` *slot*, so the three callers that pass
   * `title="...""` as a prop were silently wrong: the prop fell through to
   * `DialogRoot` as a fallthrough attribute and was never rendered, leaving every
   * dialog with an empty accessible name - screen readers announced "dialog" and
   * nothing else. The prop is now the slot's default, so both spellings work and
   * the slot still wins when a caller needs richer markup.
   */
  title?: string
  'onUpdate:open'?: (open: boolean) => void
}

const props = defineProps<DialogProps>()
const emit = defineEmits<{ 'update:open': [open: boolean] }>()
</script>

<template>
  <Dialog :open="props.open" @update:open="emit('update:open', $event)">
    <DialogPortal>
      <DialogOverlay class="fixed inset-0 z-50 bg-black/80 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0" />
      <DialogContent class="fixed left-[50%] top-[50%] z-50 grid w-full max-w-lg translate-x-[-50%] translate-y-[-50%] gap-4 border bg-background p-6 shadow-lg duration-200 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[state=open]:zoom-in-95 data-[state=closed]:slide-out-to-left-1/2 data-[state=closed]:slide-out-to-top-[48%] data-[state=open]:slide-in-from-left-1/2 data-[state=open]:slide-in-from-top-[48%] sm:rounded-lg">
        <DialogTitle class="text-lg font-semibold leading-none tracking-tight">
          <slot name="title">{{ props.title }}</slot>
        </DialogTitle>
        <DialogDescription class="text-sm text-muted-foreground">
          <slot name="description" />
        </DialogDescription>
        <slot />
        <DialogClose as-child>
          <button class="absolute right-4 top-4 rounded-sm opacity-70 ring-offset-background transition-opacity hover:opacity-100 focus:outline-none focus:ring-2 focus:ring-ring focus:ring-offset-2 disabled:pointer-events-none data-[state=open]:bg-accent data-[state=open]:text-accent-foreground">
            <X class="h-4 w-4" />
            <span class="sr-only">Close</span>
          </button>
        </DialogClose>
      </DialogContent>
    </DialogPortal>
    <slot name="trigger" />
  </Dialog>
</template>