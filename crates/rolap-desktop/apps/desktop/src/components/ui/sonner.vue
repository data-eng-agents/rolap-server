<script setup lang="ts">import { Toaster } from 'vue-sonner'
interface SonnerProps { position?: 'top-left'|'top-right'|'bottom-left'|'bottom-right'|'top-center'|'bottom-center'; theme?: 'light'|'dark'|'system'; toastOptions?: Record<string, unknown> }
const props = defineProps<SonnerProps>()
</script><template><Toaster :position="props.position || 'top-right'" :theme="props.theme || 'system'" :toastOptions="props.toastOptions || {}" /></template>