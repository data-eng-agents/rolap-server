<script setup lang="ts">
import { RouterView } from 'vue-router'
import Sonner from '@/components/ui/sonner.vue'
</script>

<template>
  <div class="min-h-screen bg-background">
    <RouterView v-slot="{ Component }">
      <component :is="Component" />
    </RouterView>
    <Sonner />
  </div>
</template>