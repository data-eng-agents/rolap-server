/**
 * Vue Composables for Structured Logging & Event Correlation
 * (`src/composables/useLogger.ts`).
 *
 * Exposes `useLogger`, `useLifecycleLogger`, `useInteractionLogger`, and
 * `useLogStream` to Vue components so UI interactions, user-triggered actions,
 * lifecycle phases, system alerts, and cross-component workspace events flow
 * through the central `StructuredLogger` (`src/lib/logger.ts`) and
 * `OlapEventBus` (`src/lib/events.ts`).
 *
 * All component-scoped subscriptions and lifecycle hooks guard with
 * `getCurrentInstance()` so composables execute cleanly both inside `<script setup>`
 * and in standalone Node unit tests.
 */

import {
  computed,
  getCurrentInstance,
  onActivated,
  onDeactivated,
  onErrorCaptured,
  onMounted,
  onUnmounted,
  ref,
} from 'vue'
import {
  OlapEventBus,
  workspaceEvents,
} from '../lib/events.ts'
import type {
  EmitEventOptions,
  OlapEventType,
  OlapWorkspaceEventMap,
  SystemAlertPayload,
  TypedEventHandler,
  UiLifecyclePhase,
  WildcardEventHandler,
  WorkspaceEventEnvelope,
} from '../lib/events.types.ts'
import {
  logger as rootLogger,
  StructuredLogger,
  type LogQueryFilter,
  type StateChangeOptions,
  type StructuredLogRecord,
  type TrackErrorOptions,
} from '../lib/logger.ts'

export interface UseLoggerOptions {
  route?: string
  baseFields?: Record<string, unknown>
  /** Automatically emit mounted/unmounted/activated/deactivated/error lifecycle events inside component setup. Defaults to `true`. */
  autoLifecycle?: boolean
  bus?: OlapEventBus
  structuredLogger?: StructuredLogger
}

export interface InteractionDetails {
  target?: string
  value?: string | number | boolean
  metadata?: Record<string, unknown>
  requestId?: string | null
}

/**
 * Primary composable exposing component-scoped structured logging, UI interaction
 * tracking, lifecycle telemetry, system alerts, and auto-cleaned bus listeners.
 */
export function useLogger(componentName: string, options: UseLoggerOptions = {}) {
  const bus = options.bus ?? workspaceEvents
  const targetLogger = options.structuredLogger ?? rootLogger
  const scoped = targetLogger.child(componentName, options.baseFields)
  const cleanups: Array<() => void> = []
  let mountedAt = 0

  const trackLifecycle = (
    phase: UiLifecyclePhase,
    detail?: string,
    extra: { route?: string; elapsedMs?: number } = {},
  ): WorkspaceEventEnvelope<'ui:lifecycle'> => {
    return bus.emit(
      'ui:lifecycle',
      {
        component: componentName,
        phase,
        detail,
        route: extra.route ?? options.route,
        elapsedMs: extra.elapsedMs,
      },
      { source: componentName, skipClientDispatcher: phase !== 'error' },
    )
  }

  const trackInteraction = (
    action: string,
    details: InteractionDetails | string = {},
  ): WorkspaceEventEnvelope<'ui:interaction'> => {
    const normalized: InteractionDetails =
      typeof details === 'string' ? { target: details } : details
    const mergedMeta =
      options.baseFields || normalized.metadata
        ? { ...(options.baseFields ?? {}), ...(normalized.metadata ?? {}) }
        : undefined

    return bus.emit(
      'ui:interaction',
      {
        component: componentName,
        action,
        target: normalized.target,
        value: normalized.value,
        metadata: mergedMeta,
        requestId: normalized.requestId ?? null,
      },
      {
        source: componentName,
        requestId: normalized.requestId ?? null,
        skipClientDispatcher: true,
      },
    )
  }

  const trackAction = async <T>(
    actionName: string,
    fn: () => Promise<T> | T,
    details: InteractionDetails = {},
  ): Promise<T> => {
    const startedAt = Date.now()
    trackInteraction(`${actionName}:start`, details)
    try {
      const result = await fn()
      const elapsedMs = Date.now() - startedAt
      scoped.info(`Action '${actionName}' completed`, {
        ...(details.metadata ?? {}),
        ...(details.target ? { target: details.target } : {}),
        elapsedMs,
      }, details.requestId)
      return result
    } catch (err) {
      const elapsedMs = Date.now() - startedAt
      scoped.trackError(`${componentName}:${actionName}`, err, {
        requestId: details.requestId ?? null,
        fields: {
          ...(details.metadata ?? {}),
          ...(details.target ? { target: details.target } : {}),
          elapsedMs,
        },
      })
      throw err
    }
  }

  const onEvent = <K extends OlapEventType>(
    type: K,
    handler: TypedEventHandler<K>,
  ): (() => void) => {
    const off = bus.on(type, handler)
    cleanups.push(off)
    return off
  }

  const onPattern = (pattern: string, handler: WildcardEventHandler): (() => void) => {
    const off = bus.onPattern(pattern, handler)
    cleanups.push(off)
    return off
  }

  const emit = <K extends OlapEventType>(
    type: K,
    payload: OlapWorkspaceEventMap[K],
    emitOpts: EmitEventOptions = {},
  ): WorkspaceEventEnvelope<K> => {
    return bus.emit(type, payload, { source: componentName, ...emitOpts })
  }

  const raiseAlert = (alert: Omit<SystemAlertPayload, 'source'> & { source?: string }) =>
    scoped.raiseAlert({ ...alert, source: alert.source ?? componentName })

  const stateChange = (description: string, change: StateChangeOptions = {}) =>
    scoped.stateChange(componentName, description, change)

  const trackError = (context: string, err: unknown, extra?: TrackErrorOptions) =>
    scoped.trackError(context, err, extra)

  const dispose = () => {
    while (cleanups.length > 0) {
      const off = cleanups.pop()
      try {
        off?.()
      } catch {
        // Safe teardown
      }
    }
  }

  if (getCurrentInstance()) {
    if (options.autoLifecycle !== false) {
      onMounted(() => {
        mountedAt = Date.now()
        trackLifecycle('mounted')
      })
      onActivated(() => {
        trackLifecycle('activated')
      })
      onDeactivated(() => {
        trackLifecycle('deactivated')
      })
      onErrorCaptured((err, _instance, info) => {
        const message = err instanceof Error ? err.message : String(err)
        trackLifecycle('error', info ? `${info}: ${message}` : message)
        scoped.trackError(`${componentName}:render`, err, {
          fields: info ? { vueInfo: info } : undefined,
        })
        // Allow parent/global error boundaries to inspect as well.
        return false
      })
    }
    onUnmounted(() => {
      if (options.autoLifecycle !== false) {
        const elapsedMs = mountedAt > 0 ? Date.now() - mountedAt : undefined
        trackLifecycle('unmounted', undefined, { elapsedMs })
      }
      dispose()
    })
  }

  return {
    component: componentName,
    debug: scoped.debug,
    info: scoped.info,
    warn: scoped.warn,
    error: scoped.error,
    stateChange,
    trackError,
    raiseAlert,
    trackInteraction,
    trackLifecycle,
    trackAction,
    emit,
    onEvent,
    onPattern,
    dispose,
  }
}

/**
 * Lightweight composable for automatic Vue component lifecycle telemetry
 * (`mounted`, `unmounted`, `activated`, `deactivated`, `error`) without
 * wiring extra interaction handlers.
 */
export function useLifecycleLogger(
  componentName: string,
  options: Omit<UseLoggerOptions, 'autoLifecycle'> = {},
) {
  const startedAt = Date.now()
  const base = useLogger(componentName, { ...options, autoLifecycle: true })
  return {
    component: base.component,
    trackPhase: base.trackLifecycle,
    uptimeMs: () => Date.now() - startedAt,
    dispose: base.dispose,
  }
}

/**
 * Focused composable exposing semantic UI interaction helpers (`logClick`,
 * `logChange`, `logSubmit`, `logToggle`) for templates and event handlers.
 */
export function useInteractionLogger(
  componentName: string,
  defaultFields: Record<string, unknown> = {},
  options: Omit<UseLoggerOptions, 'autoLifecycle' | 'baseFields'> = {},
) {
  const base = useLogger(componentName, {
    ...options,
    baseFields: defaultFields,
    autoLifecycle: false,
  })

  return {
    trackInteraction: base.trackInteraction,
    trackAction: base.trackAction,
    logClick: (target: string, metadata?: Record<string, unknown>) =>
      base.trackInteraction('click', { target, metadata }),
    logChange: (
      target: string,
      value: string | number | boolean,
      metadata?: Record<string, unknown>,
    ) => base.trackInteraction('change', { target, value, metadata }),
    logSubmit: (target: string, metadata?: Record<string, unknown>) =>
      base.trackInteraction('submit', { target, metadata }),
    logToggle: (target: string, enabled: boolean, metadata?: Record<string, unknown>) =>
      base.trackInteraction('toggle', { target, value: enabled, metadata }),
  }
}

export interface UseLogStreamOptions {
  filter?: LogQueryFilter
  maxRecords?: number
  maxAlerts?: number
  bus?: OlapEventBus
  structuredLogger?: StructuredLogger
}

/**
 * Reactive stream composable subscribing to live structured log entries and
 * system alerts for dashboards, drawers, and notification centers.
 */
export function useLogStream(options: UseLogStreamOptions = {}) {
  const targetLogger = options.structuredLogger ?? rootLogger
  const bus = options.bus ?? workspaceEvents
  const maxRecords = Math.max(1, options.maxRecords ?? 100)
  const maxAlerts = Math.max(1, options.maxAlerts ?? 25)
  const filter = options.filter ?? {}

  const recordsState = ref<StructuredLogRecord[]>(
    targetLogger.recent({ ...filter, limit: maxRecords }),
  )
  const alertsState = ref<Array<SystemAlertPayload & { alertId: string; timestamp: string }>>(
    bus
      .history({ type: 'system:alert', limit: maxAlerts })
      .map((ev) => ({
        ...ev.payload,
        alertId: ev.payload.alertId ?? ev.eventId,
        timestamp: ev.timestamp,
      })),
  )

  const refresh = () => {
    recordsState.value = targetLogger.recent({ ...filter, limit: maxRecords })
  }

  const unsubLogs = targetLogger.subscribe(() => {
    refresh()
  })

  const unsubAlerts = bus.on('system:alert', (ev) => {
    const alertId = ev.payload.alertId ?? ev.eventId
    const entry = { ...ev.payload, alertId, timestamp: ev.timestamp }
    alertsState.value = [entry, ...alertsState.value.filter((a) => a.alertId !== alertId)].slice(
      0,
      maxAlerts,
    )
  })

  const unsubDismiss = bus.on('system:alert-dismissed', (ev) => {
    alertsState.value = alertsState.value.filter((a) => a.alertId !== ev.payload.alertId)
  })

  const dismissAlert = (alertId: string, reason: 'user' | 'timeout' | 'resolved' = 'user') => {
    bus.emit('system:alert-dismissed', { alertId, reason }, { source: 'useLogStream' })
  }

  const clearLogs = () => {
    targetLogger.clear()
    recordsState.value = []
  }

  const dispose = () => {
    unsubLogs()
    unsubAlerts()
    unsubDismiss()
  }

  if (getCurrentInstance()) {
    onUnmounted(dispose)
  }

  return {
    records: computed(() => recordsState.value),
    alerts: computed(() => alertsState.value),
    refresh,
    dismissAlert,
    clearLogs,
    dispose,
  }
}
