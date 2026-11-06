/**
 * Pure filter model for the Filter Builder.
 *
 * Draft vs applied: the user edits a `draft` filter; `apply()` promotes it to
 * the `applied` set (exactly one request); `cancel()` discards the draft.
 * Operators depend on the column kind (per-kind operator matrix).
 *
 * Framework-free, unit-tested under node:test.
 */
export type FilterKind = 'text' | 'numeric' | 'temporal' | 'boolean'

export type FilterOp =
  | 'eq'
  | 'ne'
  | 'gt'
  | 'lt'
  | 'gte'
  | 'lte'
  | 'between'
  | 'contains'
  | 'startsWith'
  | 'endsWith'
  | 'in'
  | 'isNull'
  | 'isNotNull'

export interface Filter {
  id: string
  column: string
  kind: FilterKind
  op: FilterOp
  /** Serialized value (e.g. "2026-11-06" or "10,20" for between/in). */
  value: string
  /** Whether this filter is currently applied to the query. */
  applied: boolean
}

export interface FilterState {
  applied: Filter[]
  draft: Filter | null
}

export const NULL_LABEL = '(null)'

/** Per-kind operator matrix. */
const OPERATORS: Record<FilterKind, FilterOp[]> = {
  text: ['eq', 'ne', 'contains', 'startsWith', 'endsWith', 'in', 'isNull', 'isNotNull'],
  numeric: ['eq', 'ne', 'gt', 'lt', 'gte', 'lte', 'between', 'in', 'isNull', 'isNotNull'],
  temporal: ['eq', 'ne', 'gt', 'lt', 'gte', 'lte', 'between', 'in', 'isNull', 'isNotNull'],
  boolean: ['eq', 'ne', 'isNull', 'isNotNull'],
}

export function operatorsFor(kind: FilterKind): FilterOp[] {
  return [...OPERATORS[kind]]
}

/** Whether an operator requires a value (isNull/isNotNull do not). */
export function opRequiresValue(op: FilterOp): boolean {
  return op !== 'isNull' && op !== 'isNotNull'
}

/** Whether an operator takes two values (between/in). */
export function opTakesTwoValues(op: FilterOp): boolean {
  return op === 'between' || op === 'in'
}

/** Human label for an operator (used in UI and chips). */
export function opLabel(op: FilterOp): string {
  const labels: Record<FilterOp, string> = {
    eq: 'equals', ne: 'does not equal', gt: 'greater than', lt: 'less than',
    gte: 'greater than or equal', lte: 'less than or equal',
    between: 'between', contains: 'contains', startsWith: 'starts with',
    endsWith: 'ends with', in: 'in', isNull: 'is null', isNotNull: 'is not null',
  }
  return labels[op]
}

/** Create a fresh draft filter for a column. */
export function newDraft(
  id: string,
  column: string,
  kind: FilterKind,
): Filter {
  const ops = operatorsFor(kind)
  return {
    id,
    column,
    kind,
    op: ops[0],
    value: '',
    applied: false,
  }
}

/** Validate a draft filter; returns messages (empty = valid). */
export function validate(f: Filter): string[] {
  const msgs: string[] = []
  if (!f.column) msgs.push('Column is required')
  if (opRequiresValue(f.op)) {
    const v = (f.value ?? '').trim()
    if (v === '') msgs.push(`Value is required for ${opLabel(f.op)}`)
    else if (f.op === 'between') {
      const parts = v.split(',').map((s) => s.trim()).filter(Boolean)
      if (parts.length !== 2) msgs.push('Between needs two values separated by a comma')
    } else if (f.op === 'in') {
      const parts = v.split(',').map((s) => s.trim()).filter(Boolean)
      if (parts.length === 0) msgs.push('In needs at least one value')
    }
  }
  return msgs
}

/** Whether a draft differs from empty (has a column and a usable op/value). */
export function hasDraft(f: Filter | null | undefined): boolean {
  return !!f && !!f.column
}

/** Apply the draft: promote to applied, clear draft. Returns new state. */
export function apply(state: FilterState): FilterState {
  const draft = state.draft
  if (!draft) return state
  if (validate(draft).length > 0) return state // invalid drafts cannot be applied
  const next = {
    ...state,
    draft: null,
    applied: [...state.applied, { ...draft, applied: true, id: draft.id || crypto.randomUUID() }],
  }
  return next
}

/** Cancel: discard the draft, restoring to the applied set (no-op on applied). */
export function cancel(state: FilterState): FilterState {
  return { ...state, draft: null }
}

/** Remove an applied filter by id. */
export function removeFilter(state: FilterState, id: string): FilterState {
  return {
    ...state,
    applied: state.applied.filter((f) => f.id !== id),
  }
}

/** Start editing a new filter (sets draft). */
export function startDraft(state: FilterState, f: Filter): FilterState {
  return { ...state, draft: { ...f, applied: false } }
}

/** Update the draft's field. */
export function updateDraft(
  state: FilterState,
  patch: Partial<Filter>,
): FilterState {
  if (!state.draft) return state
  return { ...state, draft: { ...state.draft, ...patch } }
}
