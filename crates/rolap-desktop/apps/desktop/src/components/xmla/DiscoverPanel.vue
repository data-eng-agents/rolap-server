<script setup lang="ts">
import { ref, onMounted } from 'vue'
import {
  Database, Box, SquareDimensions, GitBranch, Layers,
  Activity, RefreshCw, Plus, Trash2, Copy, Download,
} from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Select from '@/components/ui/select.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import { useToast } from '@/composables/useToast'
import { invoke } from '@/lib/tauri'

/**
 * The rowsets this server actually serves.
 *
 * These names must match `SUPPORTED` in crates/rolap-xmla/src/discover.rs. The
 * panel previously offered `DISCOVER_*` request types, which are the DSO/Analysis
 * *verb* names, not rowset names - the server implements none of them, so every
 * option in the dropdown answered "unknown Discover request type" and the panel
 * was dead on arrival.
 *
 * Cube-scoped rowsets (MEASURES, DIMENSIONS, HIERARCHIES, LEVELS, MEMBERS) take
 * a `CUBE_NAME` restriction. It is the only restriction the server accepts;
 * anything else is rejected with UnsupportedRestriction.
 */
const requestTypes = [
  { value: 'MDSCHEMA_CUBES', label: 'Cubes (MD)', icon: Box },
  { value: 'MDSCHEMA_MEASURES', label: 'Measures (MD)', icon: Activity },
  { value: 'MDSCHEMA_DIMENSIONS', label: 'Dimensions (MD)', icon: SquareDimensions },
  { value: 'MDSCHEMA_HIERARCHIES', label: 'Hierarchies (MD)', icon: GitBranch },
  { value: 'MDSCHEMA_LEVELS', label: 'Levels (MD)', icon: Layers },
  { value: 'MDSCHEMA_MEMBERS', label: 'Members (MD)', icon: Database },
  { value: 'DISCOVER_CSDL_METADATA', label: 'Tabular CSDL ($metadata)', icon: Database },
  { value: 'TMSCHEMA_MODELS', label: 'Tabular Models', icon: Box },
  { value: 'TMSCHEMA_TABLES', label: 'Tabular Tables', icon: Layers },
  { value: 'TMSCHEMA_MEASURES', label: 'Tabular Measures', icon: Activity },
]

/** Rowsets that take a CUBE_NAME restriction to be scoped. */
const CUBE_SCOPED = new Set([
  'MDSCHEMA_MEASURES',
  'MDSCHEMA_DIMENSIONS',
  'MDSCHEMA_HIERARCHIES',
  'MDSCHEMA_LEVELS',
  'MDSCHEMA_MEMBERS',
])

/** The only restriction names the server accepts; anything else is rejected. */
const restrictionKeys = [{ value: 'CUBE_NAME', label: 'CUBE_NAME' }]

const selectedType = ref('MDSCHEMA_CUBES')
const restrictions = ref<Array<{ key: string; value: string }>>([])
const properties = ref<Array<{ key: string; value: string }>>([])
const result = ref<string>('')
const loading = ref(false)
const viewMode = ref<'xml' | 'pretty'>('pretty')
const toast = useToast()

const formatXml = (xml: string) => {
  let formatted = ''
  let indent = ''
  const tab = '  '
  xml.split(/>\s*</).forEach((node) => {
    if (node.match(/^\/\//)) {
      formatted += indent + node + '>\n'
    } else if (node.match(/^<\?/) || node.match(/^<[^\/]/)) {
      formatted += indent + '<' + node + '>\n'
      if (!node.match(/^<\?/) && !node.match(/^<[^\/]*\/$/)) indent += tab
    } else if (node.match(/^<\//)) {
      indent = indent.slice(0, -tab.length)
      formatted += indent + '</' + node + '>\n'
    } else {
      formatted += indent + '<' + node + '>\n'
    }
  })
  return formatted.trim()
}

const executeDiscover = async () => {
  loading.value = true
  result.value = ''
  try {
    const res = await invoke<string>('xmla_discover', {
        requestType: selectedType.value,
        // These were collected by the form and silently dropped: the command took
        // only `requestType` and the envelope hardcoded an empty RestrictionList.
        // A `CUBE_NAME` restriction is the difference between "all cubes" and the
        // measures of one.
        restrictions: restrictions.value
          .filter((r) => r.key && r.value)
          .map((r) => [r.key, r.value]),
        properties: properties.value
          .filter((p) => p.key)
          .map((p) => [p.key, p.value]),
      })
    result.value = res
    toast.success('Success')
  } catch (e: any) {
    result.value = e?.message || 'Error'
    toast.error('Error')
  } finally {
    loading.value = false
  }
}

const onTypeChange = (value: string) => {
  selectedType.value = value
  executeDiscover()
}

const copyResult = async () => {
  await navigator.clipboard.writeText(result.value)
  toast.success('Copied')
}

const downloadResult = () => {
  const blob = new Blob([result.value], { type: 'application/xml' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = `discover_${selectedType.value.toLowerCase()}.xml`
  a.click()
  URL.revokeObjectURL(url)
}

const addRestriction = () => {
  // Defaulted rather than blank: `CUBE_NAME` is the only restriction the server
  // accepts, so an empty key only ever produced
  // "restriction '' is not supported for this request type".
  restrictions.value = [...restrictions.value, { key: 'CUBE_NAME', value: '' }]
}

const removeRestriction = (index: number) => {
  restrictions.value = restrictions.value.filter((_, i) => i !== index)
}

const addProperty = () => {
  properties.value = [...properties.value, { key: '', value: '' }]
}

const removeProperty = (index: number) => {
  properties.value = properties.value.filter((_, i) => i !== index)
}

onMounted(executeDiscover)
</script>

<template>
  <div class="space-y-6">
    <div class="grid grid-cols-1 lg:grid-cols-3 gap-6">
      <Card class="lg:col-span-1">
        <div class="p-4 border-b">
          <div class="mb-4">
            <Select
              :model-value="selectedType"
              :options="requestTypes"
              class="w-full"
              @update:model-value="onTypeChange"
            />
          </div>
          <h3 class="font-medium mb-4">Discover Parameters</h3>
          <div class="space-y-4">
            <div>
              <Label class="text-sm font-medium mb-2 block">Restrictions</Label>
              <div class="space-y-2">
                <div v-for="(r, i) in restrictions" :key="i" class="flex gap-2">
                  <Select
                    v-model="r.key"
                    class="flex-1"
                    :options="restrictionKeys"
                    placeholder="CUBE_NAME"
                  />
                  <Input v-model="r.value" type="text" class="flex-1" placeholder="Cube name" />
                  <Button @click="removeRestriction(i)" variant="ghost" size="icon">
                    <Trash2 class="h-4 w-4" />
                  </Button>
                </div>
                <Button @click="addRestriction" variant="outline" size="sm">
                  <Plus class="mr-1 h-3 w-3" /> Add
                </Button>
                <p v-if="CUBE_SCOPED.has(selectedType)" class="text-xs text-muted-foreground">
                  {{ selectedType }} is cube-scoped: add a CUBE_NAME restriction to scope it to one
                  cube. Without one the server uses the first cube in the model.
                </p>
              </div>
            </div>
            <div>
              <Label class="text-sm font-medium mb-2 block">Properties</Label>
              <div class="space-y-2">
                <div v-for="(p, i) in properties" :key="i" class="flex gap-2">
                  <Input v-model="p.key" type="text" class="flex-1" placeholder="Key" />
                  <Input v-model="p.value" type="text" class="flex-1" placeholder="Value" />
                  <Button @click="removeProperty(i)" variant="ghost" size="icon">
                    <Trash2 class="h-4 w-4" />
                  </Button>
                </div>
                <Button @click="addProperty" variant="outline" size="sm">
                  <Plus class="mr-1 h-3 w-3" /> Add
                </Button>
              </div>
            </div>
          </div>
        </div>
      </Card>

      <Card class="lg:col-span-2 flex flex-col">
        <div class="p-4 border-b flex items-center justify-between">
          <h2 class="font-medium">XML / Pretty XML</h2>
          <div class="flex items-center gap-2">
            <Button @click="viewMode = 'pretty'" :variant="viewMode === 'pretty' ? 'default' : 'outline'" size="sm">Pretty XML</Button>
            <Button @click="viewMode = 'xml'" :variant="viewMode === 'xml' ? 'default' : 'outline'" size="sm">XML</Button>
            <Button @click="copyResult" :disabled="!result" variant="outline" size="sm">
              <Copy class="mr-1 h-3 w-3" /> Copy
            </Button>
            <Button @click="downloadResult" :disabled="!result" variant="outline" size="sm">
              <Download class="mr-1 h-3 w-3" /> Download
            </Button>
          </div>
        </div>
        <div class="flex-1 p-4 overflow-auto min-h-[400px]">
          <div v-if="loading" class="flex items-center justify-center h-full text-muted-foreground">
            <RefreshCw class="h-8 w-8 animate-spin mr-2" /> Loading...
          </div>
          <div v-else-if="!result" class="text-center text-muted-foreground py-12">
            Choose a Discover request type and press Discover.
          </div>
          <pre v-else class="whitespace-pre-wrap font-mono text-sm bg-muted/50 p-4 rounded">{{ viewMode === 'pretty' ? formatXml(result) : result }}</pre>
        </div>
      </Card>
    </div>
  </div>
</template>
