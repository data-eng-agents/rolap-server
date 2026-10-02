<script setup lang="ts">
import { ref, onMounted, watch } from 'vue'
import { Plus, Trash2, Wifi, Edit, TestTube, Save } from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import Badge from '@/components/ui/badge.vue'
import Dialog from '@/components/ui/dialog.vue'
import { useToast } from '@/composables/useToast'
import { invoke } from '@/lib/tauri'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import type {} from 'vue'

interface Connection {
  id: string
  name: string
  type: string
  host: string
  port: number
  user: string
  password: string
  database: string
  schema_file: string
  active: boolean
}

const connections = ref<Connection[]>([])
const loading = ref(false)
const dialogOpen = ref(false)
const editing = ref<Connection | null>(null)
const form = ref({
  name: '',
  type: 'clickhouse',
  host: '127.0.0.1',
  port: 9000,
  user: 'rolap',
  password: 'rolap',
  database: 'foodmart',
  schema_file: 'foodmart.yaml',
})
const toast = useToast()

const fetchConnections = async () => {
  loading.value = true
  try {
    const saved = localStorage.getItem('olapassist_connections')
    if (saved) {
      connections.value = JSON.parse(saved)
    }
  } catch {
    connections.value = []
  } finally {
    loading.value = false
  }
}

const saveConnections = () => {
  localStorage.setItem('olapassist_connections', JSON.stringify(connections.value))
}

const openDialog = (conn?: Connection) => {
  editing.value = conn || null
  if (conn) {
    form.value = { ...conn }
  } else {
    form.value = {
      name: '',
      type: 'clickhouse',
      host: '127.0.0.1',
      port: 9000,
      user: 'rolap',
      password: 'rolap',
      database: 'foodmart',
      schema_file: 'foodmart.yaml',
    }
  }
  dialogOpen.value = true
}

const submitForm = async () => {
  if (!form.value.name || !form.value.host || !form.value.database) {
    toast.error('Name, host, and database are required')
    return
  }
  if (editing.value) {
    const idx = connections.value.findIndex(c => c.id === editing.value!.id)
    if (idx >= 0) connections.value[idx] = { ...form.value, id: editing.value.id, active: editing.value.active }
  } else {
    connections.value.push({ ...form.value, id: crypto.randomUUID(), active: false })
  }
  saveConnections()
  dialogOpen.value = false
  toast.success('Saved')
}

const deleteConnection = (id: string) => {
  connections.value = connections.value.filter(c => c.id !== id)
  saveConnections()
  toast.success('Deleted')
}

const setActive = (id: string) => {
  connections.value.forEach(c => { c.active = c.id === id })
  saveConnections()
  toast.success('Set as active')
}

// `conn` is accepted because the row button passes it, but the XMLA probe goes
// to the configured server endpoint rather than to that row's host - so this
// reports server reachability, not per-connection health. Named `_conn` to say
// so at the call site; a per-connection probe needs a dedicated command.
const testConnection = async (_conn: Connection) => {
  toast.info('Testing server connection...')
  try {
    // A reachability probe asks for the cube list. It used to ask for
    // DISCOVER_DATASOURCES, which is a DSO enumeration request the server does
    // not implement, so every probe - success or failure - was really testing
    // whether Discover rejected an unknown request type.
    await invoke('xmla_discover', {
      requestType: 'MDSCHEMA_CUBES',
      restrictions: {},
      properties: {},
    })
    toast.success('Server reachable')
  } catch {
    toast.error('Connection failed')
  }
}

onMounted(fetchConnections)

/**
 * `Connections > Add connection` / `Connections > Edit connection`.
 *
 * The dialog is a step of the journey rather than a floating overlay, so it gets
 * a crumb. Without it, opening the dialog left the trail reading "Connections"
 * with no indication that the list behind it was blocked - and the dialog has no
 * accessible name of its own (see dialog.vue), so the header is the only place
 * the current step is named.
 */
const { setBreadcrumbs } = useBreadcrumbs()

function syncBreadcrumbs() {
  setBreadcrumbs([
    { label: 'Connections', to: '/connections' },
    ...(dialogOpen.value
      ? [{ label: editing.value ? `Edit ${editing.value.name}` : 'Add connection' }]
      : []),
  ])
}

watch([dialogOpen, () => editing.value?.name], syncBreadcrumbs, { immediate: true })
</script>

<template>
  <div class="space-y-6">
    <div class="flex items-center justify-between">
      <div>
        <h1 class="text-3xl font-bold tracking-tight">Connections</h1>
        <p class="text-muted-foreground">No connections configured.</p>
      </div>
      <Button @click="openDialog()">
        <Plus class="mr-2 h-4 w-4" />
        Add Connection
      </Button>
    </div>

    <Card v-if="connections.length === 0">
      <div class="py-12 text-center text-muted-foreground">
        No connections configured.
      </div>
    </Card>

    <div v-else class="space-y-4">
      <Card v-for="conn in connections" :key="conn.id" class="flex items-center justify-between p-4">
        <div class="flex items-center gap-4 flex-1 min-w-0">
          <div class="flex h-10 w-10 items-center justify-center rounded-lg bg-primary/10">
            <Database class="h-5 w-5 text-primary" />
          </div>
          <div class="min-w-0">
            <div class="flex items-center gap-2">
              <h3 class="font-medium truncate">{{ conn.name }}</h3>
              <Badge v-if="conn.active" variant="default">Active</Badge>
            </div>
            <p class="text-sm text-muted-foreground truncate">{{ conn.host }}:{{ conn.port }} / {{ conn.database }}</p>
          </div>
        </div>
        <div class="flex items-center gap-2 ml-4">
          <Button @click="testConnection(conn)" :disabled="loading" variant="outline" size="sm" title="Test connection" aria-label="Test connection">
            <TestTube class="mr-1 h-3 w-3" /> Test
          </Button>
          <Button @click="setActive(conn.id)" :disabled="conn.active || loading" variant="outline" size="sm" title="Use connection" aria-label="Use connection">
            <Wifi class="mr-1 h-3 w-3" /> Use
          </Button>
          <Button @click="openDialog(conn)" variant="ghost" size="icon" title="Edit connection" aria-label="Edit connection">
            <Edit class="h-4 w-4" />
          </Button>
          <Button @click="deleteConnection(conn.id)" variant="ghost" size="icon" class="text-destructive" title="Delete connection" aria-label="Delete connection">
            <Trash2 class="h-4 w-4" />
          </Button>
        </div>
      </Card>
    </div>

    <Dialog v-model:open="dialogOpen" :title="editing ? 'Edit Connection' : 'Add Connection'">
      <form @submit.prevent="submitForm" class="space-y-4 p-4">
        <div class="space-y-2">
          <Label for="name">Name</Label>
          <Input id="name" v-model="form.name" placeholder="Name" />
        </div>
        <div class="space-y-2">
          <Label for="type">Type</Label>
          <select id="type" v-model="form.type" class="input">
            <option value="clickhouse">ClickHouse</option>
            <option value="doris">Doris</option>
          </select>
        </div>
        <div class="grid grid-cols-2 gap-4">
          <div class="space-y-2">
            <Label for="host">Host</Label>
            <Input id="host" v-model="form.host" placeholder="Host" />
          </div>
          <div class="space-y-2">
            <Label for="port">Port</Label>
            <Input id="port" type="number" v-model.number="form.port" placeholder="Port" />
          </div>
        </div>
        <div class="grid grid-cols-2 gap-4">
          <div class="space-y-2">
            <Label for="user">User</Label>
            <Input id="user" v-model="form.user" placeholder="User" />
          </div>
          <div class="space-y-2">
            <Label for="password">Password</Label>
            <Input id="password" type="password" v-model="form.password" placeholder="Password" />
          </div>
        </div>
        <div class="space-y-2">
          <Label for="database">Database</Label>
          <Input id="database" v-model="form.database" placeholder="Database" />
        </div>
        <div class="space-y-2">
          <Label for="schema_file">Schema file</Label>
          <Input id="schema_file" v-model="form.schema_file" placeholder="Schema file" />
        </div>
        <div class="flex justify-end gap-2 pt-4">
          <Button type="button" @click="dialogOpen = false" variant="outline">Cancel</Button>
          <Button type="submit" :disabled="loading">
            <Save class="mr-2 h-4 w-4" />
            Save
          </Button>
        </div>
      </form>
    </Dialog>
  </div>
</template>