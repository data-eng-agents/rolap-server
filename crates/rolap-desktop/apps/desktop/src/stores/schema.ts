import { defineStore } from 'pinia'
import { ref } from 'vue'
import { invoke } from '@/lib/tauri'
import { emitWorkspaceEvent } from '@/lib/events'

export interface SchemaFile {
  path: string
  name: string
  kind: 'xml' | 'yaml'
  content: string
  diskContent: string
  dirty: boolean
}

export interface ValidationError {
  line: number
  col: number
  message: string
  severity: 'error' | 'warning'
}

export interface ValidationCheck {
  level: 'L1' | 'L2' | 'L3' | 'L3b' | 'L4'
  origin: 'local' | 'server'
  name: string
  passed: boolean
  errors: ValidationError[]
}

export interface ValidationResult {
  ok: boolean
  degraded: boolean
  checks: ValidationCheck[]
}

export interface ArchiveEntry {
  timestamp: string
  bakPath: string
  metaPath: string
  author: string
  diffSummary: string
  validationPassed: boolean
}

export const useSchemaStore = defineStore('schema', () => {
  const files = ref<SchemaFile[]>([])
  const activePath = ref<string | null>(null)
  const validation = ref<ValidationResult | null>(null)
  const archive = ref<ArchiveEntry[]>([])
  const validating = ref(false)
  const saving = ref(false)

  const activeFile = () => files.value.find((f) => f.path === activePath.value) ?? null

  const loadFiles = async () => {
    const res = await invoke<{ files: Array<{ path: string; name: string; kind: string }> }>(
      'list_schema_files',
    )
    files.value = res.files.map((f) => ({
      path: f.path,
      name: f.name,
      kind: (f.kind === 'xml' ? 'xml' : 'yaml') as 'xml' | 'yaml',
      content: '',
      diskContent: '',
      dirty: false,
    }))
    if (!activePath.value && files.value.length > 0) {
      await selectFile(files.value[0].path)
    }
  }

  const selectFile = async (path: string) => {
    activePath.value = path
    validation.value = null
    const res = await invoke<{ content: string }>('read_schema_file', { path })
    const file = files.value.find((f) => f.path === path)
    if (file) {
      file.content = res.content
      file.diskContent = res.content
      file.dirty = false
      emitWorkspaceEvent(
        'schema:selected',
        { path: file.path, name: file.name },
        { source: 'schema' },
      )
    }
  }

  const updateContent = (content: string) => {
    const file = activeFile()
    if (!file) return
    file.content = content
    file.dirty = content !== file.diskContent
  }

  const validate = async () => {
    const file = activeFile()
    if (!file) return
    validating.value = true
    try {
        const local = await invoke<ValidationResult>('validate_local', {
        path: file.path,
        content: file.content,
      })
      const remote = await invoke<ValidationResult>('validate_schema_remote', {
        path: file.path,
        content: file.content,
      })
      const checks = [
        ...(local.checks as ValidationCheck[]),
        ...(remote.checks as ValidationCheck[]),
      ]
      const degraded = remote.degraded === true
      const ok = checks.every((c) => c.passed)
      validation.value = {
        ok,
        degraded,
        checks,
      }
      const errorCount = checks.reduce((sum, c) => sum + (c.errors?.length ?? 0), 0)
      emitWorkspaceEvent(
        'schema:validated',
        { path: file.path, ok, degraded, errorCount },
        { source: 'schema', skipClientDispatcher: true },
      )
    } finally {
      validating.value = false
    }
  }

  const save = async (): Promise<{ noop?: boolean } | null> => {
    const file = activeFile()
    if (!file) return null
    saving.value = true
    try {
        const res = await invoke<{ noop?: boolean; archive_path?: string }>(
        'save_schema_file_archived',
        {
          path: file.path,
          content: file.content,
          expected_disk: file.diskContent,
        },
      )
      file.diskContent = file.content
      file.dirty = false
      if (res.archive_path) {
        await loadArchive()
      }
      emitWorkspaceEvent(
        'schema:saved',
        { path: file.path, noop: res.noop === true, archivePath: res.archive_path },
        { source: 'schema' },
      )
      return { noop: res.noop === true }
    } finally {
      saving.value = false
    }
  }

  const loadArchive = async () => {
    const file = activeFile()
    if (!file) return
    const res = await invoke<{ archives: ArchiveEntry[] }>('list_schema_archive', {
      path: file.path,
    })
    archive.value = res.archives
  }

  const restore = async (archivePath: string) => {
    const file = activeFile()
    if (!file) return
    await invoke('restore_schema_archive', { path: file.path, archive_path: archivePath })
    emitWorkspaceEvent(
      'schema:restored',
      { path: file.path, archivePath },
      { source: 'schema' },
    )
    await selectFile(file.path)
    await loadArchive()
  }

  const createFile = async (path: string, content: string) => {
    await invoke('save_schema_file_archived', {
      path,
      content,
      expected_disk: '',
    })
    await loadFiles()
    await selectFile(path)
  }

  return {
    files,
    activePath,
    validation,
    archive,
    validating,
    saving,
    activeFile,
    loadFiles,
    selectFile,
    updateContent,
    validate,
    save,
    loadArchive,
    restore,
    createFile,
  }
}, {
  persist: {
    pick: ['activePath'],
  },
})
