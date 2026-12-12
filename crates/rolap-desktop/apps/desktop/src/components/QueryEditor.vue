<script setup lang="ts">
import { ref, onMounted, onUnmounted, nextTick, watch } from 'vue'
import { monaco } from '@/monaco'
import {
  formatMdx,
  parseServerMdxErrors,
  registerMdxLanguage,
  validateMdxSyntax,
  type CubeMeta,
  type MdxDiagnostic,
} from '@/lib/mdxLanguage'
import { useThemeStore } from '@/stores/theme'

/**
 * One Monaco editor for the lifetime of this component, with a *model* per tab.
 *
 * Switching tabs calls `editor.setModel()` rather than recreating the editor,
 * preserving per-tab text and undo state cheaply.
 */
const props = defineProps<{
  content: string
  language?: string
  /** Identifies the document behind `content` (the query tab id). */
  modelKey?: string
  theme?: string
  /** Semantic cubes used for MDX autocomplete, hover metadata, and live linting. */
  cubes?: CubeMeta[]
  /** Latest backend XMLA / MDX execution error string to project onto Monaco markers. */
  serverError?: string | null
}>()

const emit = defineEmits<{
  'update:content': [value: string]
  diagnostics: [items: MdxDiagnostic[]]
  'cursor-change': [pos: { line: number; col: number; hasSelection: boolean }]
}>()

const editorRef = ref<HTMLDivElement>()

/**
 * Keep the Monaco instance out of `ref()` (microsoft/monaco-editor#3154):
 * Vue's deep reactivity proxy wedges inside `editor.setModel()`.
 */
let editor: monaco.editor.IStandaloneCodeEditor | null = null
const ready = ref(false)
let model: monaco.editor.ITextModel | null = null
const models = new Map<string, monaco.editor.ITextModel>()
let applying = false
let lintTimer: ReturnType<typeof setTimeout> | null = null

const themeStore = useThemeStore()

const isDarkTheme = () => {
  if (themeStore.mode === 'dark') return true
  if (themeStore.mode === 'light') return false
  return window.matchMedia?.('(prefers-color-scheme: dark)').matches ?? false
}

const requestedLanguage = () => (props.language || 'plaintext').toLowerCase()

const languageId = () => {
  const requested = requestedLanguage()
  if (monaco.languages.getLanguages().some((entry) => entry.id === requested)) {
    return requested
  }
  return 'plaintext'
}

const currentTheme = () => {
  const dark = isDarkTheme()
  if (requestedLanguage() === 'mdx') {
    return dark ? 'olap-mdx-dark' : 'olap-mdx-light'
  }
  return dark ? 'vs-dark' : 'vs'
}

const toMonacoMarkers = (items: MdxDiagnostic[]) =>
  items.map((d) => ({
    severity:
      d.severity === 'error'
        ? (monaco.MarkerSeverity?.Error ?? 8)
        : (monaco.MarkerSeverity?.Warning ?? 4),
    message: d.message,
    startLineNumber: d.startLine,
    startColumn: d.startCol,
    endLineNumber: d.endLine,
    endColumn: Math.max(d.startCol + 1, d.endCol),
  }))

const runMdxDiagnostics = (immediate = false) => {
  if (lintTimer) clearTimeout(lintTimer)
  const execute = () => {
    const activeModel = editor?.getModel()
    if (!activeModel || requestedLanguage() !== 'mdx') {
      emit('diagnostics', [])
      if (activeModel) {
        monaco.editor?.setModelMarkers?.(activeModel, 'mdx-lint', [])
        monaco.editor?.setModelMarkers?.(activeModel, 'mdx-server', [])
      }
      return
    }
    const text = activeModel.getValue()
    const clientItems = validateMdxSyntax(text, props.cubes ?? [])
    const serverItems = parseServerMdxErrors(props.serverError, text)
    const combined = [...serverItems, ...clientItems]
    emit('diagnostics', combined)
    monaco.editor?.setModelMarkers?.(activeModel, 'mdx-lint', toMonacoMarkers(clientItems))
    monaco.editor?.setModelMarkers?.(activeModel, 'mdx-server', toMonacoMarkers(serverItems))
  }

  if (immediate) execute()
  else lintTimer = setTimeout(execute, 180)
}

const emitCursor = () => {
  if (!editor) return
  const sel = editor.getSelection?.()
  const pos = sel
    ? { line: sel.startLineNumber, col: sel.startColumn }
    : { line: 1, col: 1 }
  const hasSelection = sel ? !sel.isEmpty() : false
  emit('cursor-change', { ...pos, hasSelection })
}

const modelKeyFor = (key?: string) => key ?? '__shared__'

const createModel = (value: string, key?: string) => {
  const resolved = languageId()
  const extension = resolved === 'plaintext' ? 'txt' : resolved
  const uri = key
    ? monaco.Uri.parse(`inmemory://query/${encodeURIComponent(key)}.${extension}`)
    : undefined
  return monaco.editor.createModel(value, resolved, uri)
}

const setModel = (value: string) => {
  if (!editor) return
  applying = true
  try {
    const key = modelKeyFor(props.modelKey)
    let next = models.get(key)
    if (!next || next.isDisposed()) {
      next = createModel(value, key)
      models.set(key, next)
    } else if (next.getValue() !== value) {
      next.setValue(value)
    }
    editor.setModel(next)
  } finally {
    applying = false
  }
  editor.layout()
  runMdxDiagnostics(true)
  emitCursor()
}

const revealLine = (line: number, col = 1) => {
  if (!editor) return
  const m = editor.getModel()
  if (!m) return
  const clamped = Math.max(1, Math.min(line, m.getLineCount()))
  const column = Math.max(1, Math.min(col, m.getLineMaxColumn(clamped)))
  editor.revealLineInCenter(clamped)
  editor.setPosition({ lineNumber: clamped, column })
  editor.focus()
}

/** Insert an MDX snippet at the current cursor/selection and focus the editor. */
const insertSnippet = (text: string): boolean => {
  if (!editor) return false
  const m = editor.getModel()
  if (!m) return false
  const lineCount = m.getLineCount()
  const endCol = m.getLineMaxColumn(lineCount)
  const range = editor.getSelection?.() ?? new monaco.Range(lineCount, endCol, lineCount, endCol)
  editor.executeEdits('cube-explorer', [
    {
      range,
      text,
      forceMoveMarkers: true,
    },
  ])
  editor.focus()
  return true
}

/** Read currently highlighted text (used by `Run Selection` in Query Console). */
const getSelectionText = (): string => {
  if (!editor) return ''
  const m = editor.getModel()
  const sel = editor.getSelection?.()
  if (!m || !sel || sel.isEmpty()) return ''
  return m.getValueInRange(sel)
}

/** Format the current MDX document deterministically while preserving undo history. */
const formatMdxDocument = (): boolean => {
  if (!editor || requestedLanguage() !== 'mdx') return false
  const current = editor.getValue()
  const formatted = formatMdx(current)
  if (!formatted || formatted === current) return false
  const m = editor.getModel()
  if (m && typeof m.getFullModelRange === 'function') {
    editor.executeEdits('format-mdx', [
      {
        range: m.getFullModelRange(),
        text: formatted,
        forceMoveMarkers: true,
      },
    ])
  } else {
    editor.setValue(formatted)
  }
  runMdxDiagnostics(true)
  editor.focus()
  return true
}

defineExpose({ revealLine, insertSnippet, getSelectionText, formatMdxDocument })

onMounted(async () => {
  await nextTick()
  if (!editorRef.value || editor) return

  registerMdxLanguage(monaco, () => props.cubes ?? [])

  model = createModel(props.content, modelKeyFor(props.modelKey))
  models.set(modelKeyFor(props.modelKey), model)
  editor = monaco.editor.create(editorRef.value, {
    model,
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

  editor.onDidChangeModelContent(() => {
    if (applying) return
    emit('update:content', editor!.getValue())
    runMdxDiagnostics(false)
  })

  editor.onDidChangeCursorPosition?.(() => {
    emitCursor()
  })
  editor.onDidChangeCursorSelection?.(() => {
    emitCursor()
  })

  editor.onDidLayoutChange(() => {
    if (!ready.value) ready.value = true
  })
  requestAnimationFrame(() => {
    if (!ready.value) ready.value = true
  })

  runMdxDiagnostics(true)
  emitCursor()
})

onUnmounted(() => {
  if (lintTimer) clearTimeout(lintTimer)
  const attached = editor?.getModel() ?? null
  editor?.setModel(null)
  editor?.dispose()
  if (attached && !attached.isDisposed()) attached.dispose()
  for (const m of models.values()) {
    if (!m.isDisposed()) m.dispose()
  }
  models.clear()
  model = null
  editor = null
  ready.value = false
})

watch(
  () => props.modelKey,
  () => {
    if (!editor) return
    setModel(props.content)
  },
)

watch(
  () => props.content,
  (newVal) => {
    if (!editor || applying) return
    if (editor.getValue() === newVal) return
    applying = true
    try {
      editor.setValue(newVal)
    } finally {
      applying = false
    }
    runMdxDiagnostics(false)
  },
)

watch(
  () => [props.cubes, props.serverError],
  () => {
    runMdxDiagnostics(true)
  },
  { deep: false },
)

watch(
  () => themeStore.mode,
  () => {
    if (editor) monaco.editor.setTheme(currentTheme())
  },
)
</script>

<template>
  <div ref="editorRef" class="w-full h-full" :data-monaco-ready="ready ? 'true' : 'false'" />
</template>
