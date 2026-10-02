/**
 * Stand-in for `@/monaco`, used only when the E2E suite opts in with
 * `OLAP_E2E_MONACO=stub` (see `vite.config.ts`).
 *
 * The editor is replaced with an object exposing the surface `QueryEditor.vue`
 * touches. This keeps the deterministic browser suite fast. If that surface
 * grows, this stub must grow with it; a missing method shows up as a failed
 * test rather than a silent pass.
 *
 * WHAT THIS HIDES: the real editor is where the Query example freeze lived. It
 * was reproduced by running the same suite with OLAP_E2E_MONACO unset; that is
 * the check to repeat if editor behavior changes. The stub keeps the default
 * suite fast and deterministic, not a substitute for that check.
 */

type Listener = () => void

interface StubModel {
  uri: { toString: () => string }
  getValue: () => string
  setValue: (value: string) => void
  getLineCount: () => number
  getLineMaxColumn: (line: number) => number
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
    getLineCount: () => text.split('\n').length,
    getLineMaxColumn: (line: number) => (text.split('\n')[line - 1] ?? '').length + 1,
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

const createStubEditor = (initial?: StubModel) => {
  let attached = initial ?? createStubModel('', 'inmemory://stub')
  const listeners = new Set<Listener>()
  const emit = () => {
    listeners.forEach((fn) => fn())
  }

  return {
    getValue: () => attached.getValue(),
    // Route direct editor writes through the model and then notify the editor's
    // listeners, matching the observable behaviour QueryEditor depends on.
    setValue: (next: string) => {
      attached.setValue(next)
      emit()
    },
    setModel: (model: StubModel | null) => {
      if (model) attached = model
    },
    getModel: () => attached,
    onDidChangeModelContent: (fn: Listener) => {
      listeners.add(fn)
      return {
        dispose: () => {
          listeners.delete(fn)
        },
      }
    },
    // QueryEditor uses this only as a readiness signal in tests; invoke once the
    // editor object exists.
    onDidLayoutChange: (fn: Listener) => {
      queueMicrotask(fn)
      return { dispose: () => {} }
    },
    revealLineInCenter: () => {},
    setPosition: () => {},
    focus: () => {},
    layout: () => {},
    dispose: () => {
      listeners.clear()
    },
  }
}

export const monaco = {
  Uri: {
    parse: (text: string) => ({ toString: () => text }),
  },
  languages: {
    // QueryEditor falls back to plaintext for IDs Monaco does not know, so the
    // stub only needs to report the languages the app actually uses.
    getLanguages: () => [{ id: 'plaintext' }, { id: 'yaml' }, { id: 'xml' }],
  },
  editor: {
    createModel: (value = '', _language?: string, uri?: { toString: () => string }) =>
      createStubModel(value, uri?.toString?.() ?? 'inmemory://stub'),
    create: (
      _el: unknown,
      options: { value?: string; model?: StubModel } = {},
    ) => createStubEditor(options.model ?? createStubModel(options.value ?? '')),
    setTheme: () => {},
  },
}
