import { createRouter, createWebHashHistory } from 'vue-router'
import DefaultLayout from '@/layouts/default.vue'
import Index from '@/pages/Index.vue'
import Connections from '@/pages/Connections.vue'
import Schema from '@/pages/Schema.vue'
import Query from '@/pages/Query.vue'
import Xmla from '@/pages/Xmla.vue'
import Logs from '@/pages/Logs.vue'
import Settings from '@/pages/Settings.vue'

const routes = [
  {
    path: '/',
    component: DefaultLayout,
    children: [
      { path: '', name: 'dashboard', component: Index, meta: { title: 'dashboard' } },
      { path: 'connections', name: 'connections', component: Connections, meta: { title: 'connections' } },
      { path: 'schema', name: 'schema', component: Schema, meta: { title: 'schema' } },
      { path: 'query', name: 'query', component: Query, meta: { title: 'query' } },
      { path: 'xmla', name: 'xmla', component: Xmla, meta: { title: 'xmla' } },
      { path: 'logs', name: 'logs', component: Logs, meta: { title: 'logs' } },
      { path: 'settings', name: 'settings', component: Settings, meta: { title: 'settings' } },
    ],
  },
]

export default createRouter({
  history: createWebHashHistory(),
  routes,
})