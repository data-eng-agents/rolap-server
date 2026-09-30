<script setup lang="ts">
import { ScrollAreaRoot as ScrollArea, ScrollAreaScrollbar as ScrollBar } from 'reka-ui'
</script>

<template>
  <ScrollArea class="relative h-full w-full rounded-[inherit]" v-bind="$attrs" :class="$attrs.class">
    <slot />
    <ScrollBar orientation="vertical" class="flex w-2.5 flex-col items-center rounded-full bg-transparent p-1 transition-colors hover:bg-muted" />
    <ScrollBar orientation="horizontal" class="flex h-2.5 flex-row items-center rounded-full bg-transparent p-1 transition-colors hover:bg-muted" />
  </ScrollArea>
</template>