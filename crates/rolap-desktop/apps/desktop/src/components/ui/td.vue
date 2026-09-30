<script setup lang="ts">
import { cn } from '@/lib/utils'
</script>

<template>
  <td class="p-4 align-middle [&:has([role=checkbox])]:pr-0" v-bind="$attrs" :class="cn($attrs.class)">
    <slot />
  </td>
</template>

