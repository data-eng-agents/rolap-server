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

/// Scroll to and select a 1-indexed line — used by click-to-error in the
/// validation panel (SCHEMA_SPEC.md §2.4).
const revealLine = (line: number, col = 1) => {
  if (!editor.value) return
  const model = editor.value.getModel()
  if (!model) return
  const clamped = Math.max(1, Math.min(line, model.getLineCount()))
  const column = Math.max(1, Math.min(col, model.getLineMaxColumn(clamped)))
  editor.value.revealLineInCenter(clamped)
  editor.value.setPosition({ lineNumber: clamped, column })
  editor.value.focus()
}

defineExpose({ revealLine })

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
