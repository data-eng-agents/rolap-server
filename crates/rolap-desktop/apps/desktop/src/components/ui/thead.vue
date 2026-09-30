<script setup lang="ts">
import { cn } from '@/lib/utils'
</script>

<template>
  <thead class="[&_tr]:border-b" v-bind="$attrs" :class="cn($attrs.class)">
    <slot />
  </thead>
</template>

