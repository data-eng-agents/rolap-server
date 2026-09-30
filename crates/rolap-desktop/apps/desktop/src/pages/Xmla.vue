<script setup lang="ts">
import { ref, onMounted, computed } from 'vue'
import { Download, Copy, Search, ChevronDown, ChevronUp, FileCode, Database, Box, SquareDimensions, GitBranch, Layers, Activity, RefreshCw, Plus, Trash2 } from '@lucide/vue'
import Button from '@/components/ui/button.vue'
import Card from '@/components/ui/card.vue'
import Select from '@/components/ui/select.vue'
import ScrollArea from '@/components/ui/scroll-area.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import { useToast } from '@/composables/useToast'
import { invoke } from '@tauri-apps/api/core'
import type {} from 'vue'

const requestTypes = [
  { value: 'DISCOVER_DATASOURCES', label: 'Data Sources', icon: Database },
  { value: 'DISCOVER_SCHEMA_ROWSETS', label: 'Schema Rowsets', icon: FileCode },
  { value: 'DISCOVER_CATALOGS', label: 'Catalogs', icon: Database },
  { value: 'DISCOVER_CUBES', label: 'Cubes', icon: Box },
  { value: 'DISCOVER_DIMENSIONS', label: 'Dimensions', icon: SquareDimensions },
  { value: 'DISCOVER_HIERARCHIES', label: 'Hierarchies', icon: GitBranch },
  { value: 'DISCOVER_LEVELS', label: 'Levels', icon: Layers },
  { value: 'DISCOVER_MEASURES', label: 'Measures', icon: Activity },
  { value: 'DISCOVER_PROPERTIES', label: 'Properties', icon: FileCode },
  { value: 'DISCOVER_KEYWORDS', label: 'Keywords', icon: FileCode },
]

const selectedType = ref('DISCOVER_DATASOURCES')
const restrictions = ref<Array<{ key: string; value: string }>>([])
const properties = ref<Array<{ key: string; value: string }>>([])
const result = ref<string>('')
const loading = ref(false)
const viewMode = ref<'xml' | 'pretty'>('pretty')
const toast = useToast()

const escapeHtml = (text: string) => {
  const div = document.createElement('div')
  div.textContent = text
  return div.innerHTML
}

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
  return escapeHtml(formatted.trim())
}

const executeDiscover = async () => {
  loading.value = true
  result.value = ''
  try {
    const restrictionsObj = Object.fromEntries(restrictions.value.filter(r => r.key).map(r => [r.key, r.value]))
    const propertiesObj = Object.fromEntries(properties.value.filter(p => p.key).map(p => [p.key, p.value]))
    const res = await invoke<string>('xmla_discover', {
      requestType: selectedType.value,
      restrictions: restrictionsObj,
      properties: propertiesObj,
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
  restrictions.value = [...restrictions.value, { key: '', value: '' }]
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
    <div class="flex items-center justify-between">
      <div>
        <h1 class="text-3xl font-bold tracking-tight">XMLA Explorer</h1>
        <p class="text-muted-foreground">Discover / XML</p>
      </div>
      <div class="flex items-center gap-2">
        <Select v-model="selectedType" :options="requestTypes" class="w-[250px]" @change="executeDiscover" />
        <Button @click="executeDiscover" :disabled="loading">
          <Search class="mr-2 h-4 w-4" :class="{ 'animate-spin': loading }" />
          Discover
        </Button>
      </div>
    </div>

    <div class="grid grid-cols-1 lg:grid-cols-3 gap-6">
      <Card class="lg:col-span-1">
        <div class="p-4 border-b">
          <h3 class="font-medium mb-4">Discover Parameters</h3>
          <div class="space-y-4">
            <div>
              <Label class="text-sm font-medium mb-2 block">Restrictions</Label>
              <div class="space-y-2">
                <div v-for="(r, i) in restrictions" :key="i" class="flex gap-2">
                  <Input v-model="r.key" type="text" class="flex-1" placeholder="Key" />
                  <Input v-model="r.value" type="text" class="flex-1" placeholder="Value" />
                  <Button @click="removeRestriction(i)" variant="ghost" size="icon">
                    <Trash2 class="h-4 w-4" />
                  </Button>
                </div>
                <Button @click="addRestriction" variant="outline" size="sm">
                  <Plus class="mr-1 h-3 w-3" /> Add
                </Button>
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
            <Button @click="viewMode = 'pretty'" :class="viewMode === 'pretty' ? 'bg-primary text-primary-foreground' : ''" variant="outline" size="sm">Pretty XML</Button>
            <Button @click="viewMode = 'xml'" :class="viewMode === 'xml' ? 'bg-primary text-primary-foreground' : ''" variant="outline" size="sm">XML</Button>
            <Button @click="copyResult" :disabled="!result" variant="outline" size="sm">
              <Copy class="mr-1 h-3 w-3" /> Copy
            </Button>
            <Button @click="downloadResult" :disabled="!result" variant="outline" size="sm">
              <Download class="mr-1 h-3 w-3" /> Download
            </Button>
          </div>
        </div>
        <div class="flex-1 p-4 overflow-auto">
          <div v-if="loading" class="flex items-center justify-center h-full text-muted-foreground">
            <RefreshCw class="h-8 w-8 animate-spin mr-2" /> Loading...
          </div>
          <div v-else-if="!result" class="text-center text-muted-foreground py-12">
            Choose a Discover request type and press Discover.
          </div>
          <pre v-else class="whitespace-pre-wrap font-mono text-sm bg-muted/50 p-4 rounded" v-html="viewMode === 'pretty' ? formatXml(result) : escapeHtml(result)" />
        </div>
      </Card>
    </div>
  </div>
</template>