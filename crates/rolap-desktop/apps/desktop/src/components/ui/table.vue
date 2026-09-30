<script setup lang="ts">
import { cn } from '@/lib/utils'
</script>

<template>
  <table class="w-full caption-bottom text-sm" v-bind="$attrs" :class="cn($attrs.class)">
    <slot />
  </table>
</template>

