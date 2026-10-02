/**
 * Stand-in for `@/monaco`, used only when the E2E suite runs (see
 * `vite.config.ts`, gated on `OLAP_E2E`).
 *
 * The real module pulls in `monaco-editor` plus five bundled workers and sets
 * `self.MonacoEnvironment`. Loaded in a plain browser that wedges the main
 * thread hard enough that `page.evaluate` never gets a turn, which makes any
 * test of the page that hosts the editor impossible.
 *
 * What the tests actually assert is the Schema page's data flow - the preload,
 * the model summary, the file list - none of which lives in the editor. So the
 * editor is replaced with a textarea-backed object exposing just the surface
 * `QueryEditor.vue` touches. If that surface grows, this stub must grow with it;
 * a missing method here shows up as a failed test rather than a silent pass.
 */

type Listener = () => void

const createStubEditor = (initial: string) => {
  let value = initial
  const listeners: Listener[] = []
  return {
    getValue: () => value,
    setValue: (next: string) => {
      value = next
      listeners.forEach((fn) => fn())
    },
    getModel: () => ({ getLineCount: () => value.split('\n').length }),
    onDidChangeModelContent: (fn: Listener) => {
      listeners.push(fn)
      return { dispose: () => {} }
    },
    revealLineInCenter: () => {},
    setPosition: () => {},
    focus: () => {},
    layout: () => {},
    dispose: () => {
      listeners.length = 0
    },
  }
}

export const monaco = {
  editor: {
    create: (_el: unknown, _options: { value?: string } = {}) =>
      createStubEditor(_options?.value ?? ''),
    setTheme: () => {},
  },
}
