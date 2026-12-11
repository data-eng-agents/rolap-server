import { createRouter, createWebHashHistory } from 'vue-router'
import DefaultLayout from '@/layouts/default.vue'
import Index from '@/pages/Index.vue'
import OnboardingWizard from '@/pages/OnboardingWizard.vue'
import Connections from '@/pages/Connections.vue'
import ConnectionWizard from '@/pages/ConnectionWizard.vue'
import Schema from '@/pages/Schema.vue'
import CubeWizardPage from '@/pages/CubeWizardPage.vue'
import Explorer from '@/pages/Explorer.vue'
import Filter from '@/pages/Filter.vue'
import Profile from '@/pages/Profile.vue'
import Query from '@/pages/Query.vue'
import Xmla from '@/pages/Xmla.vue'
import Logs from '@/pages/Logs.vue'
import Lakehouse from '@/pages/Lakehouse.vue'
import Plans from '@/pages/Plans.vue'
import Settings from '@/pages/Settings.vue'

/**
 * The whole route table, as a single top-level entry that *is* the layout.
 *
 * Every navigable path must be a child of it. A route added as a second
 * element of this array would render with no sidebar, no header and no
 * breadcrumb row, because `App.vue` renders whatever the matched record is and
 * nothing else wraps it. That failure is silent: it logs no console error, it
 * does not freeze the renderer, and no E2E spec hard-codes the new path, so
 * nothing would fail.
 *
 * What keeps the shape honest is a test, not a convention:
 * `e2e/journeys/navigation.spec.ts` (J3.0) reads every `path:` in this array -
 * including any that has escaped `children` - visits it, and asserts the app
 * shell rendered. A new route is therefore covered the moment it is added, and
 * one that loses the layout fails loudly instead of quietly.
 *
 * Exported for that test; the app only needs the default router instance.
 */
export const routes = [
  {
    path: '/',
    component: DefaultLayout,
    children: [
      { path: '', name: 'dashboard', component: Index, meta: { title: 'dashboard' } },
      { path: 'onboarding', name: 'onboarding', component: OnboardingWizard, meta: { title: 'setup guide' } },
      { path: 'connections', name: 'connections', component: Connections, meta: { title: 'connections' } },
      { path: 'connections/new', name: 'connection-wizard', component: ConnectionWizard, meta: { title: 'new connection' } },
      { path: 'schema', name: 'schema', component: Schema, meta: { title: 'schema' } },
      { path: 'cubes/new', name: 'cube-wizard', component: CubeWizardPage, meta: { title: 'new cube' } },
      { path: 'explorer', name: 'explorer', component: Explorer, meta: { title: 'explorer' } },
      { path: 'filter', name: 'filter', component: Filter, meta: { title: 'filter' } },
      { path: 'profile', name: 'profile', component: Profile, meta: { title: 'profile' } },
      { path: 'query', name: 'query', component: Query, meta: { title: 'query' } },
      { path: 'xmla', name: 'xmla', component: Xmla, meta: { title: 'xmla' } },
      { path: 'logs', name: 'logs', component: Logs, meta: { title: 'logs' } },
      { path: 'lakehouse', name: 'lakehouse', component: Lakehouse, meta: { title: 'lakehouse' } },
      { path: 'plans', name: 'plans', component: Plans, meta: { title: 'plans & licensing' } },
      { path: 'settings', name: 'settings', component: Settings, meta: { title: 'settings' } },
      // Without this, an unknown hash renders the shell around an empty
      // RouterView - a blank page with working navigation, which reads as a
      // broken app rather than a wrong link.
      {
        path: ':pathMatch(.*)*',
        name: 'not-found',
        component: () => import('@/pages/NotFound.vue'),
        meta: { title: 'not found' },
      },
    ],
  },
]

export default createRouter({
  history: createWebHashHistory(),
  routes,
})