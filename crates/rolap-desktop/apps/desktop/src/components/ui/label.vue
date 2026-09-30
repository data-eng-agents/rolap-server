<script setup lang="ts">
import { cn } from '@/lib/utils'
</script>
<template>
  <label class="text-sm font-medium leading-none peer-disabled:cursor-not-allowed peer-disabled:opacity-70" v-bind="$attrs" :class="cn($attrs.class)">
    <slot />
  </label>
</template>