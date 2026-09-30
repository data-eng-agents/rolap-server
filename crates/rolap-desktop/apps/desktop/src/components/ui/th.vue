<script setup lang="ts">
import { cn } from '@/lib/utils'
</script>

<template>
  <th class="h-12 px-4 text-left align-middle font-medium text-muted-foreground [&:has([role=checkbox])]:pr-0" v-bind="$attrs" :class="cn($attrs.class)">
    <slot />
  </th>
</template>

