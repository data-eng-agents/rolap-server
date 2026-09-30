<script setup lang="ts">
import { ref, onMounted, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'

interface DatabaseConfig {
  name: string
  type: string
  host: string
  port: number
  user: string
  password: string
  database: string
  schema?: string
}

interface ServerConfig {
  databases: DatabaseConfig[]
  active?: string
}

const props = defineProps<{
  visible: boolean
}>()

const emit = defineEmits<{
  saved: []
  'update:visible': [value: boolean]
}>()

const loading = ref(false)
const error = ref('')
const success = ref('')

// Form state
const databases = ref<Array<DatabaseConfig>>([])
const newDatabase = ref<DatabaseConfig>({
  name: '',
  type: 'clickhouse',
  host: 'localhost',
  port: 9000,
  user: 'rolap',
  password: 'rolap',
  database: 'foodmart',
  schema: 'schemas/examples/sales_cube.yaml'
})

const activeDatabase = ref<string>('')

async function loadConfig() {
  try {
    const config = await invoke<ServerConfig>('list_databases')
    databases.value = config.databases || []
    if (config.active) {
      activeDatabase.value = config.active
    } else if (databases.value.length > 0) {
      activeDatabase.value = databases.value[0].name
    }
  } catch (e) {
    console.error('Failed to load config:', e)
  }
}

async function addDatabase() {
  if (!newDatabase.value.name || !newDatabase.value.host || !newDatabase.value.database) {
    error.value = 'Name, host, and database are required'
    return
  }

  try {
    loading.value = true
    error.value = ''
    await invoke('add_database', { database: newDatabase.value })
    await loadConfig()
    newDatabase.value = {
      name: '',
      type: 'clickhouse',
      host: 'localhost',
      port: 9000,
      user: 'rolap',
      password: 'rolap',
      database: 'foodmart',
      schema: 'schemas/examples/sales_cube.yaml'
    }
    success.value = 'Database added successfully'
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

async function removeDatabase(name: string) {
  if (!confirm(`Remove database "${name}"?`)) return

  try {
    loading.value = true
    error.value = ''
    await invoke('remove_database', { name })
    await loadConfig()
    success.value = 'Database removed successfully'
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

async function setActiveDatabase(name: string) {
  try {
    loading.value = true
    error.value = ''
    await invoke('set_active_database', { name })
    activeDatabase.value = name
    success.value = 'Active database changed'
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

onMounted(() => {
  loadConfig()
})

watch(() => props.visible, (val) => {
  if (val) loadConfig()
})
</script>

<template>
  <Transition name="fade">
    <div v-if="visible" class="fixed inset-0 z-50 flex items-center justify-center bg-black/50">
      <div class="bg-white rounded-lg shadow-xl w-full max-w-2xl mx-4 max-h-[90vh] overflow-y-auto">
        <div class="flex items-center justify-between border-b px-6 py-4">
          <h2 class="text-xl font-semibold">OlapAssist Server Configuration</h2>
          <button @click="$emit('update:visible', false)" class="text-gray-500 hover:text-gray-700 text-2xl leading-none">&times;</button>
        </div>

        <div class="p-6 space-y-6">
          <!-- Current Active Database -->
          <div v-if="activeDatabase" class="bg-blue-50 border border-blue-200 rounded-lg p-4">
            <div class="flex items-center justify-between">
              <div>
                <p class="text-sm font-medium text-blue-800">Active Database</p>
                <p class="text-lg font-semibold text-blue-900">{{ activeDatabase }}</p>
              </div>
            </div>
          </div>

          <!-- Databases List -->
          <div>
            <h3 class="text-lg font-medium mb-4">Configured Databases</h3>
            <div v-if="databases.length === 0" class="text-center text-gray-500 py-8">
              No databases configured. Add one below.
            </div>
            <div v-else class="space-y-3">
              <div v-for="db in databases" :key="db.name" class="border border-gray-200 rounded-lg p-4 flex items-center justify-between">
                <div>
                  <p class="font-medium">{{ db.name }}</p>
                  <p class="text-sm text-gray-500">{{ db.type }} • {{ db.host }}:{{ db.port }} • {{ db.database }}</p>
                </div>
                <div class="flex items-center gap-2">
                  <button
                    @click="setActiveDatabase(db.name)"
                    :disabled="activeDatabase === db.name || loading"
                    class="px-3 py-1 text-sm bg-blue-600 text-white rounded hover:bg-blue-700 disabled:opacity-50"
                  >
                    {{ activeDatabase === db.name ? 'Active' : 'Set Active' }}
                  </button>
                  <button
                    @click="removeDatabase(db.name)"
                    :disabled="loading"
                    class="px-3 py-1 text-sm bg-red-600 text-white rounded hover:bg-red-700 disabled:opacity-50"
                  >
                    Remove
                  </button>
                </div>
              </div>
            </div>
          </div>

          <!-- Add New Database Form -->
          <div class="border-t pt-6">
            <h3 class="text-lg font-medium mb-4">Add New Database</h3>
            <div class="grid grid-cols-2 gap-4">
              <div>
                <label class="block text-sm font-medium text-gray-700 mb-1">Name *</label>
                <input v-model="newDatabase.name" type="text" class="w-full border border-gray-300 rounded-lg px-3 py-2 focus:ring-2 focus:ring-blue-500 focus:border-blue-500" placeholder="e.g., foodmart" />
              </div>
              <div>
                <label class="block text-sm font-medium text-gray-700 mb-1">Type *</label>
                <select v-model="newDatabase.type" class="w-full border border-gray-300 rounded-lg px-3 py-2 focus:ring-2 focus:ring-blue-500 focus:border-blue-500">
                  <option value="clickhouse">ClickHouse</option>
                  <option value="duckdb">DuckDB (CI only)</option>
                </select>
              </div>
              <div>
                <label class="block text-sm font-medium text-gray-700 mb-1">Host *</label>
                <input v-model="newDatabase.host" type="text" class="w-full border border-gray-300 rounded-lg px-3 py-2 focus:ring-2 focus:ring-blue-500 focus:border-blue-500" placeholder="localhost" />
              </div>
              <div>
                <label class="block text-sm font-medium text-gray-700 mb-1">Port *</label>
                <input v-model.number="newDatabase.port" type="number" class="w-full border border-gray-300 rounded-lg px-3 py-2 focus:ring-2 focus:ring-blue-500 focus:border-blue-500" placeholder="9000" />
              </div>
              <div>
                <label class="block text-sm font-medium text-gray-700 mb-1">User *</label>
                <input v-model="newDatabase.user" type="text" class="w-full border border-gray-300 rounded-lg px-3 py-2 focus:ring-2 focus:ring-blue-500 focus:border-blue-500" placeholder="rolap" />
              </div>
              <div>
                <label class="block text-sm font-medium text-gray-700 mb-1">Password *</label>
                <input v-model="newDatabase.password" type="password" class="w-full border border-gray-300 rounded-lg px-3 py-2 focus:ring-2 focus:ring-blue-500 focus:border-blue-500" placeholder="••••••••" />
              </div>
              <div>
                <label class="block text-sm font-medium text-gray-700 mb-1">Database *</label>
                <input v-model="newDatabase.database" type="text" class="w-full border border-gray-300 rounded-lg px-3 py-2 focus:ring-2 focus:ring-blue-500 focus:border-blue-500" placeholder="foodmart" />
              </div>
              <div>
                <label class="block text-sm font-medium text-gray-700 mb-1">Schema File (optional)</label>
                <input v-model="newDatabase.schema" type="text" class="w-full border border-gray-300 rounded-lg px-3 py-2 focus:ring-2 focus:ring-blue-500 focus:border-blue-500" placeholder="schemas/examples/sales_cube.yaml" />
              </div>
            </div>
            <div class="mt-4 flex justify-end">
              <button
                @click="addDatabase"
                :disabled="loading"
                class="px-4 py-2 bg-blue-600 text-white rounded-lg hover:bg-blue-700 disabled:opacity-50"
              >
                {{ loading ? 'Adding...' : 'Add Database' }}
              </button>
            </div>
          </div>

          <!-- Messages -->
          <div v-if="error" class="bg-red-50 border border-red-200 text-red-700 px-4 py-3 rounded-lg">{{ error }}</div>
          <div v-if="success" class="bg-green-50 border border-green-200 text-green-700 px-4 py-3 rounded-lg">{{ success }}</div>
        </div>
      </div>
    </div>
  </Transition>
</template>

<style scoped>
.fade-enter-active,
.fade-leave-active {
  transition: opacity 0.2s ease;
}
.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}
</style>

