<script setup lang="ts">
import { ref, onMounted, onUnmounted, nextTick, watch } from 'vue'
import { monaco } from '@/monaco'
import { registerMdxLanguage, type CubeMeta } from '@/lib/mdxLanguage'
import { useThemeStore } from '@/stores/theme'

/**
 * One Monaco editor for the lifetime of this component, with a *model* per tab.
 *
 * Previously this was keyed per tab (`:key="activeTab.id"`), so switching tabs
 * destroyed and rebuilt the whole editor. That made every tab switch do the most
 * expensive possible Monaco operation. Model swapping keeps tab switching cheap
 * and preserves each tab's text and undo state while it is open.
 */
const props = defineProps<{
  content: string
  language?: string
  /** Identifies the document behind `content` (the query tab id). */
  modelKey?: string
  theme?: string
  /** Semantic cubes used for MDX autocomplete suggestions. */
  cubes?: CubeMeta[]
}>()

const emit = defineEmits<{ 'update:content': [value: string] }>()

const editorRef = ref<HTMLDivElement>()

/**
 * The editor instance is a plain variable, deliberately NOT a `ref`.
 *
 * Vue deep-proxies a `ref`'s value, and Monaco mutates its own fields constantly
 * - view state, decorations, scroll position, the model pointer. Every one of
 * those writes then goes through the reactivity proxy, which recurses and wedges
 * the renderer with no crash and no memory growth: the page simply stops
 * answering. It reproduced on `editor.setModel()` when a second query tab opened,
 * which is why the symptom looked like a layout freeze and survived every layout
 * change.
 *
 * See microsoft/monaco-editor#3154. `ready` below stays a `ref` because the
 * template renders it; the editor itself is never rendered by Vue.
 */
let editor: monaco.editor.IStandaloneCodeEditor | null = null
/**
 * True once the editor exists and has painted its first frame.
 *
 * Exposed on the container as data-ready because Monaco's first layout can be
 * expensive and synchronous. Tests and interactions should use this observable
 * readiness signal rather than assuming mount completion means interactivity.
 */
const ready = ref(false)
let model: monaco.editor.ITextModel | null = null
/** One model per open tab, so switching tabs is a setModel and nothing more. */
const models = new Map<string, monaco.editor.ITextModel>()
/** Guards the content watcher while we push text into the editor ourselves. */
let applying = false

const themeStore = useThemeStore()

const currentTheme = () => {
  if (themeStore.mode === 'dark') return 'vs-dark'
  if (themeStore.mode === 'light') return 'vs'
  return window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'vs-dark' : 'vs'
}

const requestedLanguage = () => (props.language || 'plaintext').toLowerCase()

/**
 * Resolve a registered Monaco language ID (falling back to `plaintext` if a
 * caller passes an unregistered language id).
 */
const languageId = () => {
  const requested = requestedLanguage()
  if (monaco.languages.getLanguages().some((entry) => entry.id === requested)) {
    return requested
  }
  return 'plaintext'
}

const modelKeyFor = (key?: string) => key ?? '__shared__'

const createModel = (value: string, key?: string) => {
  // A URI keeps each tab's model distinct; without one, Monaco reuses the
  // "inmemory://model/1" default and two tabs would share text. The extension
  // follows the resolved language so Monaco does not infer an unregistered
  // language from the resource path either.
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
    // Keep one model per open tab instead of disposing the previous one on
    // every switch. This also preserves per-tab undo history while the tab is
    // open. All models are released together on unmount.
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
  // Keep layout responsive after document switches.
  editor.layout()
}

/// Scroll to and select a 1-indexed line — used by click-to-error in the
/// validation panel (SCHEMA_SPEC.md §2.4).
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
  const range = editor.getSelection() ?? new monaco.Range(lineCount, endCol, lineCount, endCol)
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

defineExpose({ revealLine, insertSnippet })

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
    // Ignore our own writes, or this echoes back into the store and re-enters.
    if (applying) return
    emit('update:content', editor!.getValue())
  })

  // Let Monaco finish its first layout before declaring the editor usable.
  editor.onDidLayoutChange(() => {
    if (!ready.value) ready.value = true
  })
  // Belt and braces: some configurations never fire onDidLayoutChange.
  requestAnimationFrame(() => {
    if (!ready.value) ready.value = true
  })
})

onUnmounted(() => {
  // Release everything here rather than during normal tab switches. Detach the
  // active model before disposing the editor, then dispose every retained model.
  // getModel() returns null after the editor is disposed, so read it first.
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

// A different document: swap the model rather than rebuilding the editor.
watch(
  () => props.modelKey,
  () => {
    if (!editor) return
    setModel(props.content)
  },
)

// Same document, new text (typing, or a loadExample into the current tab).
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
  },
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
