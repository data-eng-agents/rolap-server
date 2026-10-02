import path from 'path'
import { fileURLToPath } from 'url'
import tailwindcss from '@tailwindcss/vite'
import vue from '@vitejs/plugin-vue'
import vueLayouts from 'vite-plugin-vue-layouts'
import type { UserConfig } from 'vite'

const __dirname = path.dirname(fileURLToPath(import.meta.url))

// The Playwright suite sets OLAP_E2E=1. In a plain browser the real
// monaco-editor (plus its five bundled workers) wedges the main thread so hard
// that the page never yields, so tests swap in a textarea-backed stub. Nothing
// else about the build changes, and the Tauri build never sets this.
// See src/monaco.e2e-stub.ts.
const e2e = process.env.OLAP_E2E === '1'

export default {
  plugins: [vue(), vueLayouts(), tailwindcss()],
  resolve: {
    alias: {
      // Order matters. Aliases are matched as prefixes in declaration order, and
      // '@/monaco' starts with '@', so the bare '@' rule below would swallow it
      // and resolve to src/monaco (the real editor) before this one is reached.
      ...(e2e ? { '@/monaco': path.resolve(__dirname, './src/monaco.e2e-stub.ts') } : {}),
      '@': path.resolve(__dirname, './src'),
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  build: {
    target: process.env.TAURI_ENV_PLATFORM === 'windows' ? 'chrome105' : 'safari13',
    minify: !process.env.TAURI_ENV_DEBUG ? 'esbuild' : false,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
} satisfies UserConfig