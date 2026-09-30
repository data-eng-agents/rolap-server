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
self.MonacoEnvironment = {
  getWorker(_workerId: string, label: string) {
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
  },
}

export { monaco }
