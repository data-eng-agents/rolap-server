<script setup lang="ts">
import { ref, onMounted, onUnmounted, nextTick, watch } from 'vue'
import { monaco } from '@/monaco'
import { useThemeStore } from '@/stores/theme'

const editorRef = ref<HTMLDivElement>()
const editor = ref<monaco.editor.IStandaloneCodeEditor | null>(null)
const themeStore = useThemeStore()

const props = defineProps<{
  content: string
  language?: string
  theme?: string
}>()

const emit = defineEmits<{ 'update:content': [value: string] }>()

const currentTheme = () => {
  if (themeStore.mode === 'dark') return 'vs-dark'
  if (themeStore.mode === 'light') return 'vs'
  return window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'vs-dark' : 'vs'
}

onMounted(async () => {
  await nextTick()
  if (editorRef.value && !editor.value) {
    editor.value = monaco.editor.create(editorRef.value, {
      value: props.content,
      language: props.language || 'plaintext',
      theme: currentTheme(),
      automaticLayout: true,
      minimap: { enabled: false },
      fontSize: 13,
      lineNumbers: 'on',
      scrollBeyondLastLine: false,
      wordWrap: 'on',
      tabSize: 2,
      insertSpaces: true,
      bracketPairColorization: { enabled: true },
      guides: { bracketPairs: true },
    })

    editor.value.onDidChangeModelContent(() => {
      emit('update:content', editor.value!.getValue())
    })
  }
})

onUnmounted(() => {
  editor.value?.dispose()
  editor.value = null
})

watch(() => props.content, (newVal) => {
  if (editor.value && editor.value.getValue() !== newVal) {
    editor.value.setValue(newVal)
  }
})

watch(() => themeStore.mode, () => {
  if (editor.value) {
    monaco.editor.setTheme(currentTheme())
  }
})
</script>

<template>
  <div ref="editorRef" class="w-full h-full" />
</template>
