import { createApp } from 'vue'
import { createPinia } from 'pinia'
import piniaPluginPersistedstate from 'pinia-plugin-persistedstate'
import i18n from '@/i18n'
import App from './App.vue'
import router from '@/router'
import { reportFrontendError } from '@/lib/tauri'
import '@/assets/index.css'
import '@/assets/scrollbar.css'
import '@/assets/monaco/editor.main.css'

const app = createApp(App)

const pinia = createPinia()
pinia.use(piniaPluginPersistedstate)
app.use(pinia)
app.use(router)
app.use(i18n)

// Unhandled frontend failures reach the same log as the backend. A user
// reporting "it froze" should never require a transcription when the log
// already has the entry.
window.addEventListener('error', (e) => {
  reportFrontendError(`window.error: ${e.message}`, e.error ?? e.message)
})
window.addEventListener('unhandledrejection', (e) => {
  reportFrontendError('unhandledrejection', e.reason)
})

app.mount('#app')
