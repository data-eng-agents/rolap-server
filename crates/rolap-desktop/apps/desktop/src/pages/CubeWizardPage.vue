<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { ArrowRight, CheckCircle2, Code2, Database, FileText, Server, Table2 } from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import CubeWizardWorkspace from '@/components/CubeWizardWorkspace.vue'
import { useBreadcrumbs } from '@/composables/useBreadcrumbs'
import { useToast } from '@/composables/useToast'

const route = useRoute()
const router = useRouter()
const toast = useToast()
const { setBreadcrumbs } = useBreadcrumbs()

const initialDatasource = computed(() =>
  typeof route.query.datasource === 'string' ? route.query.datasource.trim() : '',
)

const createdBanner = ref<{
  path: string
  cubeName: string
  deployed: boolean
} | null>(null)

const handleCreated = (payload: {
  path: string
  cubeName: string
  deployed: boolean
  content: string
}) => {
  createdBanner.value = {
    path: payload.path,
    cubeName: payload.cubeName,
    deployed: payload.deployed,
  }
  toast.success(
    payload.deployed
      ? `Cube '${payload.cubeName}' created and deployed`
      : `Cube '${payload.cubeName}' created at ${payload.path}`,
  )
}

onMounted(() => {
  setBreadcrumbs([
    { label: 'Schema Studio', to: '/schema' },
    { label: 'New Cube Wizard' },
  ])
})
</script>

<template>
  <div class="flex h-full min-h-[620px] flex-col gap-3">
    <!-- Compact Page Header -->
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div>
        <h1 class="text-lg font-semibold tracking-tight">New Cube Wizard</h1>
        <p class="text-xs text-fg-tertiary">
          Model a semantic cube from warehouse tables, SQL SELECT, or starter templates without hand-writing YAML.
        </p>
      </div>
      <div class="flex flex-wrap items-center gap-2">
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1.5 whitespace-nowrap px-2.5 text-xs"
          @click="router.push('/connections/new')"
        >
          <Database class="h-3.5 w-3.5" />
          Add Connection
        </Button>
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1.5 whitespace-nowrap px-2.5 text-xs"
          @click="router.push('/schema')"
        >
          <FileText class="h-3.5 w-3.5" />
          Open YAML Studio
        </Button>
      </div>
    </div>

    <!-- Post-Creation Guided Next-Step Bar -->
    <div
      v-if="createdBanner"
      data-testid="cube-created-handoff"
      class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-success/30 bg-success/10 px-4 py-3 text-xs"
    >
      <div class="flex items-center gap-2.5">
        <CheckCircle2 class="h-4 w-4 shrink-0 text-success" />
        <div>
          <span class="font-semibold text-foreground">Cube "{{ createdBanner.cubeName }}" is ready</span>
          <span class="ml-1.5 text-fg-secondary">
            ({{ createdBanner.deployed ? 'deployed to server' : `saved to ${createdBanner.path}` }})
          </span>
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <Button
          size="sm"
          class="h-7 gap-1.5 whitespace-nowrap px-2.5 text-xs"
          @click="router.push({ path: '/query', query: { mode: 'pivot', cube: createdBanner.cubeName } })"
        >
          <Table2 class="h-3.5 w-3.5" />
          Explore in Visual Pivot
          <ArrowRight class="h-3 w-3" />
        </Button>
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1.5 whitespace-nowrap px-2.5 text-xs"
          @click="router.push('/query')"
        >
          <Code2 class="h-3.5 w-3.5" />
          MDX Console
        </Button>
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1.5 whitespace-nowrap px-2.5 text-xs"
          @click="router.push('/xmla')"
        >
          <Server class="h-3.5 w-3.5" />
          Connect Excel / MCP
        </Button>
      </div>
    </div>

    <!-- Embedded Full-Page Cube Wizard Workspace -->
    <div class="flex min-h-0 flex-1 flex-col overflow-hidden rounded-xl border border-border shadow-panel">
      <CubeWizardWorkspace
        :active="true"
        :initial-datasource="initialDatasource"
        @created="handleCreated"
      />
    </div>
  </div>
</template>
