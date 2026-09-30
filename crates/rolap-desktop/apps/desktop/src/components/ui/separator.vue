<script setup lang="ts">
import { cn } from '@/lib/utils'
</script>
<template>
  <hr class="shrink-0 bg-border" v-bind="$attrs" :class="cn($attrs.class)" />
</template>