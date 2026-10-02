<script setup lang="ts">
import { useRouter } from 'vue-router'
import { ChevronRight } from '@lucide/vue'
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from '@/components/ui/breadcrumb'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'

/**
 * The page hierarchy, rendered in the header.
 *
 * Pages publish their trail through `useBreadcrumbs`, so adding breadcrumbs to a
 * page is one call and there is no per-page template to keep in sync. The
 * layout owns the rendering, which is why every page gets a consistent trail
 * shape rather than each inventing its own.
 *
 * Only entries with a `to` are clickable, and the last entry is never a link -
 * you are already there. That is what keeps the trail honest: a crumb cannot
 * promise a destination the app cannot provide.
 */
const { crumbs } = useBreadcrumbs()
const router = useRouter()

function go(to: string) {
  void router.push(to)
}

function isLast(index: number, total: number) {
  return index === total - 1
}
</script>

<template>
  <Breadcrumb v-if="crumbs.length > 0">
    <BreadcrumbList>
      <template v-for="(crumb, index) in crumbs" :key="`${crumb.label}-${index}`">
        <BreadcrumbItem>
          <!--
            A crumb may bring its own component when the label is also a control
            - Schema Studio's file crumb opens the schema picker. See Crumb.as.
          -->
          <component
            :is="crumb.as"
            v-if="crumb.as"
            :label="crumb.label"
            :title="crumb.title ?? crumb.label"
            v-bind="crumb.props ?? {}"
          />
          <!--
            A crumb with no destination is a label, not a link. Rendering it as
            a link would produce a clickable-looking crumb that silently does
            nothing, which is worse than no affordance at all.
          -->
          <BreadcrumbPage v-else-if="isLast(index, crumbs.length)" :title="crumb.title ?? crumb.label">
            {{ crumb.label }}
          </BreadcrumbPage>
          <BreadcrumbLink v-else-if="crumb.to" as-child :title="crumb.title ?? crumb.label">
            <button
              type="button"
              class="hover:text-foreground hover:bg-accent rounded-sm px-1 -mx-1 transition-colors"
              :aria-label="`Go to ${crumb.title ?? crumb.label}`"
              @click="go(crumb.to!)"
            >
              {{ crumb.label }}
            </button>
          </BreadcrumbLink>
          <span v-else class="text-muted-foreground px-1 -mx-1">{{ crumb.label }}</span>
        </BreadcrumbItem>
        <BreadcrumbSeparator v-if="!isLast(index, crumbs.length)">
          <ChevronRight class="h-3.5 w-3.5" />
        </BreadcrumbSeparator>
      </template>
    </BreadcrumbList>
  </Breadcrumb>
</template>