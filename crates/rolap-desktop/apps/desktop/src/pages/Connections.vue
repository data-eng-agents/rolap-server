<script setup lang="ts">
import { ref, computed, watch, onMounted } from 'vue'
import { useRouter } from 'vue-router'
import { Plus, Trash2, Wifi, Edit, TestTube, Save, Database, Wand2, ShieldCheck } from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import Badge from '@/components/ui/badge.vue'
import Dialog from '@/components/ui/dialog.vue'
import { useToast } from '@/composables/useToast'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import { useConnectionsStore, DB_TYPES, type Connection, type ConnectionDraft } from '@/stores/connections'
import { useLicenseStore } from '@/stores/license'
import {
  dbTypeLabel,
  defaultPortForType,
  isKnownDefaultPort,
  templatePresetFor,
} from '@/lib/connectionPresets'

const router = useRouter()
const connStore = useConnectionsStore()
const licenseStore = useLicenseStore()

const connections = computed(() => connStore.connections)
const dialogOpen = ref(false)
const editing = ref<Connection | null>(null)
const saving = ref(false)
const allowConfigStorage = ref(false)
const showConfigStorageOptIn = ref(false)
const form = ref<ConnectionDraft>(blankDraft())

function blankDraft(): ConnectionDraft {
  return {
    name: '',
    type: DB_TYPES[0].value,
    host: '127.0.0.1',
    port: 9000,
    user: 'rolap',
    password: '',
    database: 'foodmart',
    schema_file: 'foodmart_cube.yaml',
    options: {},
  }
}

const isSqlHttpEngine = computed(
  () => form.value.type === 'starrocks' || form.value.type === 'doris',
)
const isIcebergRest = computed(() => form.value.type === 'iceberg_rest')

function applyTemplate(preset: 'starrocks' | 'iceberg_rest') {
  const next = templatePresetFor(preset)
  form.value = {
    ...next,
    options: { ...next.options },
  }
}

function onTypeChange() {
  if (editing.value) return
  if (isKnownDefaultPort(Number(form.value.port))) {
    form.value.port = defaultPortForType(form.value.type)
  }
}

function setOption(key: string, value: string) {
  form.value.options = {
    ...form.value.options,
    [key]: value,
  }
}

const toast = useToast()

onMounted(() => {
  void connStore.reload()
  void licenseStore.ensureLoaded()
})

/**
 * Open the form for a new or existing database.
 *
 * The password is deliberately blank when editing. `list_databases` does not
 * return it, and a blank password is sent as "unchanged" rather than as a value
 * - so an edit that never touched the credential cannot destroy it.
 */
const openDialog = (conn?: Connection) => {
  editing.value = conn || null
  allowConfigStorage.value = false
  showConfigStorageOptIn.value = false
  form.value = conn
    ? {
        name: conn.name,
        type: conn.type,
        host: conn.host,
        port: conn.port,
        user: conn.user,
        password: '',
        database: conn.database,
        schema_file: conn.schema_file,
        options: { ...(conn.options ?? {}) },
      }
    : blankDraft()
  dialogOpen.value = true
}

const submitForm = async () => {
  if (!form.value.name || !form.value.host || !form.value.database) {
    toast.error('Name, host, and database are required')
    return
  }
  saving.value = true
  try {
    await connStore.save(form.value, editing.value?.name, allowConfigStorage.value)
    dialogOpen.value = false
    toast.success(editing.value ? 'Saved' : 'Added')
  } catch (e: any) {
    // The command rejected the edit, so nothing changed. Say why rather than
    // closing the dialog over a config that was not applied.
    const msg = String(e?.message ?? e)
    if (msg.toLowerCase().includes('keychain')) {
      showConfigStorageOptIn.value = true
    } else if (
      msg.toLowerCase().includes('requires olapassist') ||
      msg.toLowerCase().includes('requires olap reaver') ||
      msg.toLowerCase().includes('license')
    ) {
      licenseStore.openLicenseModal(msg)
    }
    toast.error(msg)
  } finally {
    saving.value = false
  }
}

/**
 * Delete, but only after saying so.
 *
 * This removed a configured database - including its credentials - immediately,
 * with no confirmation, while every other destructive action in the app asks
 * first.
 */
const confirmDelete = ref<Connection | null>(null)

const deleteConnection = async () => {
  if (!confirmDelete.value) return
  const name = confirmDelete.value.name
  try {
    await connStore.remove(name)
    confirmDelete.value = null
    toast.success(`Deleted ${name}`)
  } catch (e: any) {
    confirmDelete.value = null
    toast.error(String(e?.message ?? e))
  }
}

const setActive = async (name: string) => {
  try {
    await connStore.setActive(name)
    toast.success('Set as active')
  } catch (e: any) {
    toast.error(String(e?.message ?? e))
  }
}

/**
 * Probe the connection on the row that was pressed.
 *
 * This used to call `xmla_discover`, which reports whether the *server* is
 * reachable and ignores the row entirely - so pressing Test on a broken
 * connection said "Server reachable". It then went through the shell with the
 * credentials passed in as arguments. Now the row is named and the shell looks
 * the connection up in `OlapAssist.yaml`, so the password never reaches the
 * WebView and the probe cannot drift from what is configured.
 */
const testConnection = async (conn: Connection) => {
  toast.info(`Testing ${conn.name}...`)
  try {
    await connStore.test(conn.name)
    toast.success('Server reachable')
  } catch (e: any) {
    toast.error(String(e?.message ?? e))
  }
}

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
        <h1 class="text-lg font-semibold tracking-tight">Connections</h1>
        <!--
          Was hardcoded to "No connections configured." on every render, so it sat
          above a populated list telling you nothing was configured. The count is
          the one thing worth putting here.
        -->
        <p class="text-muted-foreground">
          {{ connections.length }} configured<span v-if="connStore.activeConnection">
            · {{ connStore.activeConnection.name }} active</span
          >
        </p>
      </div>
      <div class="flex items-center gap-2">
        <Button
          variant="outline"
          size="sm"
          class="h-8 gap-1.5 whitespace-nowrap px-3 text-xs"
          data-testid="open-connection-wizard"
          @click="router.push('/connections/new')"
        >
          <Wand2 class="h-3.5 w-3.5" />
          Connection Wizard
        </Button>
        <Button size="sm" class="h-8 gap-1.5 whitespace-nowrap px-3 text-xs" @click="openDialog()">
          <Plus class="h-3.5 w-3.5" />
          Add Connection
        </Button>
      </div>
    </div>

    <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-surface-2/50 px-3.5 py-2 text-xs">
      <div class="flex items-center gap-2 text-fg-secondary">
        <ShieldCheck class="h-4 w-4 shrink-0 text-primary" />
        <span>
          <strong class="text-foreground">ClickHouse stays free forever</strong> on Community.
          Apache Doris, StarRocks, DuckDB &amp; Iceberg REST unlock with a 14-day Trial or Pro/Enterprise key.
        </span>
      </div>
      <div class="flex items-center gap-2">
        <Button variant="ghost" size="sm" class="h-7 px-2 text-xs text-primary" @click="router.push('/plans')">
          Compare Plans
        </Button>
        <Button variant="outline" size="sm" class="h-7 px-2.5 text-xs" @click="licenseStore.openLicenseModal()">
          {{ licenseStore.isPaidOrTrial ? licenseStore.badgeLabel : 'Unlock / Trial' }}
        </Button>
      </div>
    </div>

    <!--
      A failed read is not an empty configuration. Without this the page rendered
      "No connections configured." for a YAML it could not parse, which invites
      the user to start adding databases to a file that is already broken.
    -->
    <Card v-if="connStore.loadError">
      <div class="space-y-2 p-4">
        <p class="font-medium text-destructive">Could not read OlapAssist.yaml</p>
        <p class="text-sm text-muted-foreground">{{ connStore.loadError }}</p>
        <Button variant="outline" size="sm" @click="connStore.reload()">
          Retry
        </Button>
      </div>
    </Card>

    <Card v-else-if="connections.length === 0">
      <div class="flex flex-col items-center justify-center gap-3 py-12 px-4 text-center">
        <p class="text-sm font-medium text-foreground">No connections configured.</p>
        <p class="max-w-md text-xs text-muted-foreground">
          Connect ClickHouse, StarRocks, Doris, DuckDB, or Iceberg REST using preset ports and inline reachability checks.
        </p>
        <div class="flex flex-wrap items-center justify-center gap-2">
          <Button size="sm" class="gap-1.5 whitespace-nowrap" @click="router.push('/connections/new')">
            <Wand2 class="h-3.5 w-3.5" />
            Launch Connection Wizard
          </Button>
          <Button variant="outline" size="sm" class="whitespace-nowrap" @click="openDialog()">
            Quick Add
          </Button>
        </div>
      </div>
    </Card>

    <div v-else class="space-y-4">
      <Card v-for="conn in connections" :key="conn.name" class="flex items-center justify-between p-4">
        <div class="flex items-center gap-4 flex-1 min-w-0">
          <div class="flex h-10 w-10 items-center justify-center rounded-lg bg-primary/10">
            <Database class="h-5 w-5 text-primary" />
          </div>
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2">
              <h3 class="font-medium truncate">{{ conn.name }}</h3>
              <Badge variant="secondary">{{ dbTypeLabel(conn.type) }}</Badge>
              <Badge v-if="conn.active" variant="default">Active</Badge>
              <Badge
                v-if="conn.password_in_config"
                variant="outline"
                class="border-warning/50 text-warning"
                title="Password is stored in OlapAssist.yaml. Re-enter password or use env:VAR_NAME to store it in the OS keychain."
              >
                Password in config file
              </Badge>
              <Badge v-else-if="conn.credential_storage === 'keychain'" variant="outline">
                Keychain
              </Badge>
              <Badge v-else-if="conn.credential_storage === 'env'" variant="outline">
                Env var
              </Badge>
            </div>
            <p class="text-sm text-muted-foreground truncate">{{ conn.host }}:{{ conn.port }} / {{ conn.database }}</p>
          </div>
        </div>
        <div class="flex items-center gap-2 ml-4">
          <Button @click="testConnection(conn)" variant="outline" size="sm" title="Test connection" aria-label="Test connection">
            <TestTube class="mr-1 h-3 w-3" /> Test
          </Button>
          <Button @click="setActive(conn.name)" :disabled="conn.active" variant="outline" size="sm" title="Use connection" aria-label="Use connection">
            <Wifi class="mr-1 h-3 w-3" /> Use
          </Button>
          <Button @click="openDialog(conn)" variant="ghost" size="icon" title="Edit connection" aria-label="Edit connection">
            <Edit class="h-4 w-4" />
          </Button>
          <Button @click="confirmDelete = conn" variant="ghost" size="icon" class="text-destructive" title="Delete connection" aria-label="Delete connection">
            <Trash2 class="h-4 w-4" />
          </Button>
        </div>
      </Card>
    </div>

    <Dialog v-model:open="dialogOpen" :title="editing ? 'Edit Connection' : 'Add Connection'">
      <form @submit.prevent="submitForm" class="space-y-4 p-4">
        <div v-if="!editing" class="flex flex-wrap items-center justify-between gap-2 rounded-md border bg-muted/40 p-2.5">
          <span class="text-xs text-muted-foreground">Quick templates</span>
          <div class="flex items-center gap-2">
            <Button type="button" variant="outline" size="sm" class="h-7 px-2.5 text-xs" @click="applyTemplate('starrocks')">
              StarRocks Template
            </Button>
            <Button type="button" variant="outline" size="sm" class="h-7 px-2.5 text-xs" @click="applyTemplate('iceberg_rest')">
              Iceberg REST Template
            </Button>
          </div>
        </div>
        <div class="space-y-2">
          <Label for="name">Name</Label>
          <Input id="name" v-model="form.name" placeholder="Name" />
        </div>
        <div class="space-y-2">
          <Label for="type">Type</Label>
          <select id="type" v-model="form.type" class="input" @change="onTypeChange">
            <option v-for="t in DB_TYPES" :key="t.value" :value="t.value">
              {{ t.label }}
              ({{
                licenseStore.engineRequirement(t.value) === 'community'
                  ? 'Free forever'
                  : licenseStore.supportsEngine(t.value)
                    ? 'Unlocked'
                    : licenseStore.engineRequirement(t.value) === 'enterprise'
                      ? 'Enterprise / Trial'
                      : 'Pro / Trial'
              }})
            </option>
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
            <Label for="password">Password (OS keychain or env:VAR_NAME)</Label>
            <Input
              id="password"
              type="password"
              v-model="form.password"
              :placeholder="editing ? 'Unchanged (or enter new / env:VAR_NAME)' : 'Password or env:VAR_NAME'"
              autocomplete="new-password"
            />
            <p v-if="editing" class="text-xs text-muted-foreground">
              Leave blank to keep the stored password. Secrets are stored in the OS keychain when available.
            </p>
            <label
              v-if="showConfigStorageOptIn"
              class="mt-1.5 flex items-start gap-2 rounded-md border border-warning/40 bg-warning/10 p-2 text-xs text-warning"
            >
              <input v-model="allowConfigStorage" type="checkbox" class="mt-0.5 accent-primary" />
              <span>
                OS keychain unavailable: store password in local OlapAssist.yaml (less protected; badged on connection card)
              </span>
            </label>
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

        <div v-if="isSqlHttpEngine" class="space-y-3 rounded-md border bg-muted/30 p-3">
          <p class="text-xs font-medium text-muted-foreground">SQL HTTP Engine Options</p>
          <div class="grid grid-cols-2 gap-3">
            <div class="space-y-1.5">
              <Label for="opt_catalog">Catalog</Label>
              <Input
                id="opt_catalog"
                :model-value="form.options.catalog ?? ''"
                placeholder="default_catalog"
                @update:model-value="setOption('catalog', String($event ?? ''))"
              />
            </div>
            <div class="space-y-1.5">
              <Label for="opt_fe_http_port">FE HTTP Port</Label>
              <Input
                id="opt_fe_http_port"
                :model-value="form.options.fe_http_port ?? ''"
                placeholder="8030"
                @update:model-value="setOption('fe_http_port', String($event ?? ''))"
              />
            </div>
          </div>
        </div>

        <div v-if="isIcebergRest" class="space-y-3 rounded-md border bg-muted/30 p-3">
          <p class="text-xs font-medium text-muted-foreground">
            Iceberg REST + S3 Options (DuckDB v2)
          </p>
          <div class="space-y-1.5">
            <Label for="opt_catalog_uri">Catalog URI</Label>
            <Input
              id="opt_catalog_uri"
              :model-value="form.options.catalog_uri ?? ''"
              placeholder="http://127.0.0.1:8181/api/catalog"
              @update:model-value="setOption('catalog_uri', String($event ?? ''))"
            />
          </div>
          <div class="grid grid-cols-2 gap-3">
            <div class="space-y-1.5">
              <Label for="opt_catalog_alias">Catalog Alias</Label>
              <Input
                id="opt_catalog_alias"
                :model-value="form.options.catalog_alias ?? ''"
                placeholder="lake"
                @update:model-value="setOption('catalog_alias', String($event ?? ''))"
              />
            </div>
            <div class="space-y-1.5">
              <Label for="opt_s3_region">S3 Region</Label>
              <Input
                id="opt_s3_region"
                :model-value="form.options.s3_region ?? ''"
                placeholder="us-east-1"
                @update:model-value="setOption('s3_region', String($event ?? ''))"
              />
            </div>
          </div>
          <div class="space-y-1.5">
            <Label for="opt_s3_endpoint">S3 Endpoint</Label>
            <Input
              id="opt_s3_endpoint"
              :model-value="form.options.s3_endpoint ?? ''"
              placeholder="127.0.0.1:9005"
              @update:model-value="setOption('s3_endpoint', String($event ?? ''))"
            />
          </div>
          <div class="grid grid-cols-2 gap-3">
            <div class="space-y-1.5">
              <Label for="opt_s3_ak_ref">S3 Access Key Env Ref</Label>
              <Input
                id="opt_s3_ak_ref"
                :model-value="form.options.s3_access_key_ref ?? ''"
                placeholder="env:RUSTFS_ACCESS_KEY"
                @update:model-value="setOption('s3_access_key_ref', String($event ?? ''))"
              />
            </div>
            <div class="space-y-1.5">
              <Label for="opt_s3_sk_ref">S3 Secret Key Env Ref</Label>
              <Input
                id="opt_s3_sk_ref"
                :model-value="form.options.s3_secret_key_ref ?? ''"
                placeholder="env:RUSTFS_SECRET_KEY"
                @update:model-value="setOption('s3_secret_key_ref', String($event ?? ''))"
              />
            </div>
          </div>
        </div>

        <div class="flex justify-end gap-2 pt-4">
          <Button type="button" @click="dialogOpen = false" variant="outline">Cancel</Button>
          <Button type="submit" :disabled="saving">
            <Save class="mr-2 h-4 w-4" />
            Save
          </Button>
        </div>
      </form>
    </Dialog>

    <!--
      Confirmation for a destructive action. Removing a connection also discards
      its stored credentials, and this used to happen on the first click with no
      prompt at all.
    -->
    <Dialog :open="confirmDelete !== null" :title="`Delete ${confirmDelete?.name ?? 'connection'}?`">
      <div class="space-y-4 p-4">
        <p class="text-sm text-muted-foreground">
          This removes the connection and its stored credentials from
          OlapAssist.yaml. The warehouse itself is not changed.
        </p>
        <div class="flex justify-end gap-2">
          <Button variant="outline" @click="confirmDelete = null">Cancel</Button>
          <Button variant="destructive" @click="deleteConnection">Delete</Button>
        </div>
      </div>
    </Dialog>
  </div>
</template>