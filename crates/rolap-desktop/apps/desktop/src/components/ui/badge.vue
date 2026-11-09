<script setup lang="ts">
import { tv } from 'tailwind-variants'
import { cn } from '@/lib/utils'

/**
 * Same reason as `button.vue`: `VariantProps<typeof tv(...)>` is an imported
 * generic alias that Vue's compiler cannot resolve, so the prop was never
 * registered and every badge rendered with `default` regardless of the
 * `variant` it was given.
 */
const badgeVariants = tv({
  base: 'inline-flex items-center rounded-full border px-2.5 py-0.5 text-xs font-semibold transition-colors focus:outline-none focus:ring-2 focus:ring-ring focus:ring-offset-2',
  variants: {
    variant: {
      default: 'border-transparent bg-primary text-primary-foreground hover:bg-primary/80',
      secondary: 'border-transparent bg-secondary text-secondary-foreground hover:bg-secondary/80',
      destructive: 'border-transparent bg-destructive text-destructive-foreground hover:bg-destructive/80',
      outline: 'text-foreground',
    },
  },
  defaultVariants: { variant: 'default' },
})

type BadgeVariant = 'default' | 'secondary' | 'destructive' | 'outline'

const props = defineProps<{
  variant?: BadgeVariant
  class?: string
}>()
</script>

<template>
  <span :class="cn(badgeVariants({ variant: props.variant }), props.class)" v-bind="$attrs">
    <slot />
  </span>
</template>
