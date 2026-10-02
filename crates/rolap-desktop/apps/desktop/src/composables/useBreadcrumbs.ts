import { computed, ref, type Component } from 'vue'

/**
 * A single breadcrumb entry.
 *
 * `to` is optional: the last entry is the current location and is not a link,
 * which matches the shadcn breadcrumb pattern (BreadcrumbPage, not
 * BreadcrumbLink). An entry without `to` is also how a non-navigable label is
 * expressed - a query tab name, a file name - so the trail never renders a
 * clickable crumb that goes nowhere.
 */
export interface Crumb {
  label: string
  /** Route path to navigate to. Omitted for the current, non-navigable crumb. */
  to?: string
  /** Accessible name when the visible label is an abbreviation or an icon. */
  title?: string
  /**
   * Render this crumb with a component instead of as text.
   *
   * Needed when the label is also a control - Schema Studio's last crumb is the
   * open schema file, and clicking it opens the schema picker. The page cannot
   * pass a slot to `Breadcrumbs.vue`, because that component lives in the layout
   * rather than in the page, so the component travels with the crumb instead.
   * Props are forwarded, so `SchemaPicker` receives whatever the page passes in
   * `props`; `label`/`title` are supplied automatically.
   */
  as?: Component
  /** Props forwarded to `as`. */
  props?: Record<string, unknown>
}

const crumbs = ref<Crumb[]>([])

/**
 * The current breadcrumb trail, rendered by `components/Breadcrumbs.vue`.
 *
 * This is module-level state rather than provide/inject because the trail is
 * written by a page and read by the layout - two different components in
 * different parts of the tree - and every page needs it, so a composable that
 * each page calls in setup is the right shape.
 *
 * A page declares its whole trail rather than pushing crumbs one at a time, so
 * navigating between pages cannot leave a stale ancestor behind. `setBreadcrumbs`
 * is called with the complete trail on mount and whenever the page's own state
 * changes what the trail should say.
 */
export function useBreadcrumbs() {
  const setBreadcrumbs = (next: Crumb[]) => {
    // Drop a trailing duplicate: two crumbs with the same label in a row is
    // always a bug in the caller's trail, and renders as "Schema > Schema".
    crumbs.value = next.filter((c, i) => i === 0 || c.label !== next[i - 1].label)
  }

  const clearBreadcrumbs = () => {
    crumbs.value = []
  }

  return { crumbs: computed(() => crumbs.value), setBreadcrumbs, clearBreadcrumbs }
}