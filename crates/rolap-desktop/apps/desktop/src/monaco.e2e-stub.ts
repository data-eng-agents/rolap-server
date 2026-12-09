/**
 * Stand-in for `@/monaco`, used only when the E2E suite opts in with
 * `OLAP_E2E_MONACO=stub` (see `vite.config.ts`).
 *
 * The editor is replaced with an object exposing the surface `QueryEditor.vue`
 * touches. This keeps the deterministic browser suite fast. If that surface
 * grows, this stub must grow with it; a missing method shows up as a failed
 * test rather than a silent pass.
 */

type Listener = (arg?: any) => void

interface StubModel {
  uri: { toString: () => string }
  getValue: () => string
  setValue: (value: string) => void
  getValueInRange: (range: { startLineNumber: number; startColumn: number; endLineNumber: number; endColumn: number }) => string
  getLineCount: () => number
  getLineContent: (line: number) => string
  getLineMaxColumn: (line: number) => number
  getWordUntilPosition: (pos: { lineNumber: number; column: number }) => { word: string; startColumn: number; endColumn: number }
  isDisposed: () => boolean
  dispose: () => void
  _onChange: (fn: Listener) => { dispose: () => void }
  _emit: () => void
}

const createStubModel = (value = '', uriText = 'inmemory://stub'): StubModel => {
  let text = value
  let disposed = false
  const listeners = new Set<Listener>()
  const emit = () => {
    listeners.forEach((fn) => fn())
  }

  return {
    uri: { toString: () => uriText },
    getValue: () => text,
    setValue: (next: string) => {
      text = next
      emit()
    },
    getValueInRange: () => '',
    getLineCount: () => text.split('\n').length,
    getLineContent: (line: number) => text.split('\n')[line - 1] ?? '',
    getLineMaxColumn: (line: number) => (text.split('\n')[line - 1] ?? '').length + 1,
    getWordUntilPosition: (pos: { lineNumber: number; column: number }) => ({
      word: '',
      startColumn: pos.column,
      endColumn: pos.column,
    }),
    isDisposed: () => disposed,
    dispose: () => {
      disposed = true
      listeners.clear()
    },
    _onChange: (fn: Listener) => {
      listeners.add(fn)
      return {
        dispose: () => {
          listeners.delete(fn)
        },
      }
    },
    _emit: emit,
  }
}

const recordReveal = (line: number) => {
  const w = window as unknown as { __E2E_REVEAL__?: number }
  w.__E2E_REVEAL__ = line
}

const installEditHook = (editor: { setValue: (next: string) => void }) => {
  ;(window as unknown as { __E2E_EDIT__?: { set: (value: string) => void } }).__E2E_EDIT__ = {
    set: (value: string) => editor.setValue(value),
  }
}

class StubRange {
  startLineNumber: number
  startColumn: number
  endLineNumber: number
  endColumn: number
  constructor(sL: number, sC: number, eL: number, eC: number) {
    this.startLineNumber = sL
    this.startColumn = sC
    this.endLineNumber = eL
    this.endColumn = eC
  }
  isEmpty() {
    return this.startLineNumber === this.endLineNumber && this.startColumn === this.endColumn
  }
}

const createStubEditor = (initial?: StubModel) => {
  let attached = initial ?? createStubModel('', 'inmemory://stub')
  const listeners = new Set<Listener>()
  const cursorListeners = new Set<Listener>()
  const selectionListeners = new Set<Listener>()
  let position = { lineNumber: 1, column: 1 }

  const emit = () => {
    listeners.forEach((fn) => fn())
  }

  return {
    getValue: () => attached.getValue(),
    setValue: (next: string) => {
      attached.setValue(next)
      emit()
    },
    setModel: (model: StubModel | null) => {
      if (model) attached = model
    },
    getModel: () => attached,
    getSelection: () => new StubRange(position.lineNumber, position.column, position.lineNumber, position.column),
    executeEdits: (_source: string, edits: Array<{ text: string }>) => {
      const inserted = edits.map((e) => e.text).join('')
      const cur = attached.getValue()
      attached.setValue(cur ? `${cur}${inserted}` : inserted)
      emit()
      return true
    },
    onDidChangeModelContent: (fn: Listener) => {
      listeners.add(fn)
      return {
        dispose: () => {
          listeners.delete(fn)
        },
      }
    },
    onDidChangeCursorPosition: (fn: Listener) => {
      cursorListeners.add(fn)
      return {
        dispose: () => {
          cursorListeners.delete(fn)
        },
      }
    },
    onDidChangeCursorSelection: (fn: Listener) => {
      selectionListeners.add(fn)
      return {
        dispose: () => {
          selectionListeners.delete(fn)
        },
      }
    },
    onDidLayoutChange: (fn: Listener) => {
      queueMicrotask(fn)
      return { dispose: () => {} }
    },
    revealLineInCenter: (line: number) => {
      recordReveal(line)
    },
    setPosition: (pos: { lineNumber: number; column: number }) => {
      position = pos
      recordReveal(pos.lineNumber)
      cursorListeners.forEach((fn) => fn({ position: pos }))
    },
    focus: () => {},
    layout: () => {},
    dispose: () => {
      listeners.clear()
      cursorListeners.clear()
      selectionListeners.clear()
    },
  }
}

export const monaco = {
  Range: StubRange,
  MarkerSeverity: {
    Hint: 1,
    Info: 2,
    Warning: 4,
    Error: 8,
  },
  Uri: {
    parse: (text: string) => ({ toString: () => text }),
  },
  languages: {
    getLanguages: () => [{ id: 'plaintext' }, { id: 'mdx' }, { id: 'yaml' }, { id: 'xml' }],
    register: () => {},
    setLanguageConfiguration: () => {},
    setMonarchTokensProvider: () => {},
    registerCompletionItemProvider: () => ({ dispose: () => {} }),
    registerHoverProvider: () => ({ dispose: () => {} }),
    CompletionItemKind: {
      Keyword: 17,
      Function: 1,
      Value: 13,
      Field: 3,
      Struct: 22,
    },
    CompletionItemInsertTextRule: {
      InsertAsSnippet: 4,
    },
  },
  editor: {
    createModel: (value = '', _language?: string, uri?: { toString: () => string }) =>
      createStubModel(value, uri?.toString?.() ?? 'inmemory://stub'),
    create: (_el: unknown, options: { value?: string; model?: StubModel } = {}) => {
      const editor = createStubEditor(options.model ?? createStubModel(options.value ?? ''))
      installEditHook(editor)
      return editor
    },
    defineTheme: () => {},
    setTheme: () => {},
    setModelMarkers: () => {},
  },
}
