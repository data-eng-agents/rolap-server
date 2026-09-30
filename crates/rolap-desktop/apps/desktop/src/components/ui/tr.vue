<script setup lang="ts">
import { cn } from '@/lib/utils'
</script>

<template>
  <tr class="border-b transition-colors hover:bg-muted/50 data-[state=selected]:bg-muted" v-bind="$attrs" :class="cn($attrs.class)">
    <slot />
  </tr>
</template>

