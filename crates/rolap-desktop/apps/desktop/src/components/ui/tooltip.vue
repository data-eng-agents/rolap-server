<script setup lang="ts">
// reka-ui v2 renamed the root to TooltipRoot; the v1 `Tooltip` export is gone,
// so the old import was undefined and the tooltip could not render.
import { TooltipRoot, TooltipTrigger, TooltipContent, TooltipProvider } from 'reka-ui'
interface TooltipProps { content: string; side?: 'top'|'right'|'bottom'|'left'; align?: 'start'|'center'|'end'; sideOffset?: number }
const props = defineProps<TooltipProps>()
</script>
<template>
  <TooltipProvider><TooltipRoot :side="props.side || 'top'" :align="props.align || 'center'" :sideOffset="props.sideOffset || 4">
    <TooltipTrigger as-child><slot name="trigger" /></TooltipTrigger>
    <TooltipContent class="z-50 overflow-hidden rounded-md border bg-popover px-3 py-1.5 text-sm text-popover-foreground shadow-md animate-in fade-in-0 zoom-in-95 data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2" v-bind="$attrs" :class="$attrs.class">{{ props.content }}</TooltipContent>
  </TooltipRoot></TooltipProvider>
</template>