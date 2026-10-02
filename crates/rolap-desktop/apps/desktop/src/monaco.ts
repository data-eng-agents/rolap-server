import * as monaco from 'monaco-editor'
import editorWorker from 'monaco-editor/editor/editor.worker?worker'
import jsonWorker from 'monaco-editor/language/json/json.worker?worker'
import cssWorker from 'monaco-editor/language/css/css.worker?worker'
import htmlWorker from 'monaco-editor/language/html/html.worker?worker'
import tsWorker from 'monaco-editor/language/typescript/ts.worker?worker'

// Fully local Monaco: workers are bundled by Vite (no CDN fetch).
//
// Import paths deliberately omit the `esm/vs/` prefix — monaco-editor's
// package.json `exports` map already rewrites `monaco-editor/*` to
// `./esm/vs/*.js`. Spelling out `esm/vs/...` double-prefixes the path and
// fails to resolve. YAML needs no worker: it is a bundled basic-language
// definition, not a language service.

// One worker per language, reused. Monaco can request a worker for each model it
// opens, so memoising by label avoids constructing more OS threads than the
// language service needs.
const workers = new Map<string, Worker>()

self.MonacoEnvironment = {
  getWorker(_workerId: string, label: string) {
    const existing = workers.get(label)
    if (existing) return existing

    const create = () => {
      switch (label) {
        case 'json':
          return new jsonWorker()
        case 'css':
        case 'scss':
        case 'less':
          return new cssWorker()
        case 'html':
        case 'handlebars':
        case 'razor':
          return new htmlWorker()
        case 'typescript':
        case 'javascript':
          return new tsWorker()
        default:
          return new editorWorker()
      }
    }

    const worker = create()
    workers.set(label, worker)
    return worker
  },
}

export { monaco }
