<script setup lang="ts">
import { tv } from 'tailwind-variants'
import { cn } from '@/lib/utils'

/**
 * Variants are declared as literal unions, not
 * `defineProps<Props extends VariantProps<typeof tv>>()`.
 *
 * `VariantProps` resolves to an imported generic alias, and Vue's compiler
 * cannot see through it: the props are never registered, so `variant` and
 * `size` fall into `$attrs` as plain attributes and every button renders with
 * the `default`/`default` classes. The unions below are the same set the `tv()`
 * config defines, and `buttonVariants`' own types keep them in sync - add a
 * variant here and the mismatch surfaces in typecheck.
 */
const buttonVariants = tv({
  base: 'inline-flex items-center justify-center whitespace-nowrap rounded-md text-sm font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 active:scale-[0.98]',
  variants: {
    variant: {
      default: 'bg-primary text-primary-foreground hover:bg-primary/90',
      destructive: 'bg-destructive text-destructive-foreground hover:bg-destructive/90',
      outline: 'border border-input bg-background hover:bg-accent hover:text-accent-foreground',
      secondary: 'bg-secondary text-secondary-foreground hover:bg-secondary/80',
      ghost: 'hover:bg-accent hover:text-accent-foreground',
      link: 'text-primary underline-offset-4 hover:underline',
    },
    size: {
      default: 'h-10 px-4 py-2',
      sm: 'h-9 rounded-md px-3',
      lg: 'h-11 rounded-md px-8',
      xl: 'h-12 rounded-md px-10',
      icon: 'h-10 w-10',
    },
  },
  defaultVariants: { variant: 'default', size: 'default' },
})

type ButtonVariant = 'default' | 'destructive' | 'outline' | 'secondary' | 'ghost' | 'link'
type ButtonSize = 'default' | 'sm' | 'lg' | 'xl' | 'icon'

const props = defineProps<{
  variant?: ButtonVariant
  size?: ButtonSize
  class?: string
  disabled?: boolean
  type?: 'button' | 'submit' | 'reset'
}>()
</script>

<template>
  <button
    :type="props.type ?? 'button'"
    :class="cn(buttonVariants({ variant: props.variant, size: props.size }), props.class)"
    :disabled="props.disabled"
    v-bind="$attrs"
  >
    <slot />
  </button>
</template>
