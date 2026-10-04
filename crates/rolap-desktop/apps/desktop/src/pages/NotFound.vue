<script setup lang="ts">
import { computed } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Button from '@/components/ui/button.vue'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'

/**
 * Shown for any unmatched route.
 *
 * Without it a bad hash renders the app shell around an empty `RouterView`: the
 * sidebar and header still work, so the page looks like a bug rather than a wrong
 * link, and there is nothing telling you where you actually are.
 */
const route = useRoute()
const router = useRouter()

const attempted = computed(() => String(route.fullPath || '/'))

useBreadcrumbs().setBreadcrumbs([
  { label: 'Not found', to: '/' },
  { label: attempted.value },
])
</script>

<template>
  <div class="flex flex-col items-center justify-center py-16 text-center">
    <p class="font-mono text-sm text-muted-foreground">{{ attempted }}</p>
    <h1 class="mt-2 text-2xl font-bold tracking-tight">No such page</h1>
    <p class="mt-2 max-w-md text-sm text-muted-foreground">
      That address does not match anything in this app. Check the link, or head back to the
      dashboard.
    </p>
    <Button class="mt-6" @click="router.push('/')">Back to Dashboard</Button>
  </div>
</template>