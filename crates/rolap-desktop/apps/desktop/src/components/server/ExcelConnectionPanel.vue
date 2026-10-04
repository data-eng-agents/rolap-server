<script setup lang="ts">
import { computed } from 'vue'
import { Server } from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Label from '@/components/ui/label.vue'
import Badge from '@/components/ui/badge.vue'
import { useToast } from '@/composables/useToast'
import {
  describeControlPlaneError,
  excelConnectionString,
  xmlaEndpoint,
  type ServerConnectionStatus,
} from '@/lib/xmla/excel-connection'

/**
 * Excel connection details for the configured rolap-server.
 *
 * This panel is intentionally Excel-only. Power BI model import and DAX remain
 * out of scope, and this panel must not imply that they have been validated.
 *
 * It receives only the saved server endpoint, reachability state, credential
 * presence, and active database. It never receives a password, so neither the
 * rendered page nor either copied value can contain one.
 */
const props = defineProps<{
  savedServerUrl: string
  connected: boolean
  connectionError: string | null
  hasCredentials: boolean
  activeDatabase: string
}>()

const toast = useToast()

const endpoint = computed<string | null>(() => {
  try {
    return xmlaEndpoint(props.savedServerUrl)
  } catch {
    return null
  }
})

const providerConnectionString = computed(() =>
  endpoint.value ? excelConnectionString(endpoint.value) : '',
)

const status = computed<ServerConnectionStatus>(() => {
  if (props.connected) return 'connected'
  if (!props.connectionError) return 'unknown'
  return describeControlPlaneError(props.connectionError).status
})

const statusText = computed(() => {
  switch (status.value) {
    case 'connected':
      return 'Ready for Excel'
    case 'authentication-required':
      return 'Server credentials required'
    case 'server-auth-disabled':
      return 'Server authentication disabled'
    case 'unreachable':
      return 'Server unreachable'
    default:
      return 'Status unknown'
  }
})

const statusGuidance = computed(() => {
  switch (status.value) {
    case 'connected':
      return 'When Excel prompts for credentials, enter the server username and password configured above. They are not part of either copied value.'
    case 'authentication-required':
      return 'Enter the matching server username and password above, then use Save & Test before copying these values into Excel.'
    case 'server-auth-disabled':
      return 'The server has no ROLAP_USERNAME/ROLAP_PASSWORD configured. Excel can connect only after server authentication is configured and the server is restarted.'
    case 'unreachable':
      return 'Start the configured server before using these values in Excel.'
    default:
      return props.connectionError ?? 'The server connection has not been checked.'
  }
})

const connectionDetail = computed(() =>
  props.connectionError ? describeControlPlaneError(props.connectionError).message : null,
)

async function copyText(value: string, label: string) {
  if (!value) {
    toast.error(`${label} is unavailable for the current server URL`)
    return
  }
  try {
    await navigator.clipboard.writeText(value)
    toast.success(`${label} copied`)
  } catch {
    toast.error(`Could not copy ${label.toLowerCase()}`)
  }
}
</script>

<template>
  <Card data-testid="excel-connection">
    <div class="p-4 border-b flex items-center gap-2">
      <Server class="h-5 w-5 text-primary" />
      <h2 class="font-medium">Excel connection</h2>
      <Badge :variant="status === 'connected' ? 'default' : 'destructive'">
        {{ statusText }}
      </Badge>
    </div>
    <div class="p-4 space-y-4">
      <p class="text-sm text-muted-foreground">
        Connect Excel to the saved rolap-server endpoint. Warehouse rows on the
        Connections page are not the Excel endpoint: they describe ClickHouse
        databases, while Excel needs this server URL.
      </p>

      <div class="space-y-2">
        <Label>XMLA endpoint</Label>
        <div class="flex flex-col gap-2 sm:flex-row sm:items-center">
          <code
            data-testid="excel-endpoint"
            class="min-w-0 flex-1 break-all rounded bg-muted px-2 py-1 font-mono text-sm"
          >
            {{ endpoint ?? 'Enter and save a valid http(s) server URL first' }}
          </code>
          <Button :disabled="!endpoint" @click="copyText(endpoint ?? '', 'XMLA endpoint')">
            Copy endpoint
          </Button>
        </div>
      </div>

      <div class="space-y-2">
        <Label>Provider connection string</Label>
        <pre
          data-testid="excel-connection-string"
          class="overflow-x-auto whitespace-pre-wrap break-all rounded bg-muted px-2 py-1 font-mono text-sm"
        >{{ providerConnectionString || 'Unavailable' }}</pre>
        <div>
          <Button
            :disabled="!providerConnectionString"
            variant="outline"
            @click="copyText(providerConnectionString, 'Provider connection string')"
          >
            Copy connection string
          </Button>
        </div>
        <p class="text-xs text-muted-foreground">
          This string identifies the provider and endpoint. It never contains a
          password.
        </p>
      </div>

      <div class="grid gap-4 sm:grid-cols-2">
        <div>
          <p class="text-sm text-muted-foreground">Server credentials</p>
          <p class="font-medium">{{ hasCredentials ? 'Configured' : 'Not configured' }}</p>
        </div>
        <div>
          <p class="text-sm text-muted-foreground">Active database</p>
          <p class="font-medium">{{ activeDatabase || 'Unknown' }}</p>
        </div>
      </div>

      <ol class="list-decimal space-y-1 pl-5 text-sm text-muted-foreground">
        <li>Paste the endpoint or provider string into Excel’s From Analysis Services workflow.</li>
        <li>Enter the server username and password when Excel prompts for them.</li>
        <li>Choose the active database shown above when Excel asks for a catalog.</li>
      </ol>

      <p class="text-sm">{{ statusGuidance }}</p>
      <p v-if="connectionDetail" class="font-mono text-xs text-muted-foreground">
        {{ connectionDetail }}
      </p>
      <p class="text-xs text-muted-foreground">
        Excel-only. Power BI model import and DAX remain out of scope and have not
        been validated.
      </p>
    </div>
  </Card>
</template>
