/**
 * Deterministic SQL formatter.
 *
 * Capitalises keywords, puts each major clause on its own line, and indents
 * comma-separated lists. Deterministic: the same input always produces the
 * same output. Used by the SQL Panel (DESKTOP_UI_SPEC.md §3.8, T-UNIT-09).
 *
 * Framework-free, unit-tested under node:test.
 */
const KEYWORDS = new Set([
  'select', 'from', 'where', 'and', 'or', 'not', 'in', 'like', 'is', 'null',
  'on', 'join', 'inner', 'left', 'right', 'outer', 'cross', 'group', 'by',
  'order', 'having', 'limit', 'offset', 'as', 'case', 'when', 'then', 'else',
  'end', 'union', 'all', 'exists', 'between', 'asc', 'desc',
])

// Single-word clause starters. `GROUP BY` / `ORDER BY` are handled in the
// word loop as two-token clauses, because the tokeniser splits on whitespace.
const CLAUSE_KEYWORDS = new Set([
  'select', 'from', 'where', 'having', 'limit', 'union', 'all',
])

/** Tokenise SQL into words, quoted strings and single-char punctuation. */
function tokenise(sql: string): { type: 'word' | 'string' | 'punct'; value: string }[] {
  const tokens: { type: 'word' | 'string' | 'punct'; value: string }[] = []
  let i = 0
  while (i < sql.length) {
    const ch = sql[i]
    if (/\s/.test(ch)) { i++; continue }
    if (ch === "'" || ch === '"') {
      const quote = ch
      let j = i + 1
      let value = ''
      while (j < sql.length && sql[j] !== quote) {
        if (sql[j] === '\\' && j + 1 < sql.length) { value += sql[j + 1]; j += 2 }
        else { value += sql[j]; j++ }
      }
      tokens.push({ type: 'string', value: quote + value + (sql[j] === quote ? quote : '') })
      i = j + 1
      continue
    }
    if (/[,();]/.test(ch)) { tokens.push({ type: 'punct', value: ch }); i++; continue }
    if (/[\w]/.test(ch)) {
      let j = i
      while (j < sql.length && /[\w_]/.test(sql[j])) j++
      tokens.push({ type: 'word', value: sql.slice(i, j) })
      i = j
      continue
    }
    // Any other single character (e.g. = . * > <) is its own punct token.
    tokens.push({ type: 'punct', value: ch })
    i++
  }
  return tokens
}

/** Format a SQL string deterministically. */
export function formatSql(sql: string): string {
  if (!sql.trim()) return ''

  const tokens = tokenise(sql)
  const out: string[] = []
  let indent = 0
  let line = ''

  const flush = () => {
    const trimmed = line.trim()
    if (trimmed.length > 0) out.push(' '.repeat(indent * 2) + trimmed)
    line = ''
  }

  // Append a token, inserting a space only where SQL reads better with one.
  // No space after an opening bracket, a dot, or another opening bracket:
  // `sum(x)` and `a.b` must survive formatting unchanged, and the e2e suite
  // asserts on `sum("unit_sales")`.
  const append = (text: string) => {
    const last = line.slice(-1)
    const needsSpace = line.trim().length > 0 && !/[(.[]/.test(last)
    line += (needsSpace ? ' ' : '') + text
  }

  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i]

    if (t.type === 'string') {
      append(t.value)
      continue
    }

    if (t.type === 'punct') {
      if (t.value === ',') {
        line += ','
        flush() // comma-separated items each on their own line
      } else if (t.value === '(') {
        // Function calls keep the parenthesis attached: `sum(x)`, not `sum (x)`.
        const last = line.slice(-1)
        line += /[\w"')\]]/.test(last) ? '(' : line.trim() ? ' (' : '('
      } else if (t.value === ')') {
        line += ')'
        indent = Math.max(0, indent - 1)
      } else if (t.value === ';') {
        line += ';'
        flush()
      } else if (t.value === '.') {
        line += '.' // qualified names have no spaces around the dot
      } else {
        // operators like = * > <
        append(t.value)
      }
      continue
    }

    // word
    const lower = t.value.toLowerCase()

    // Two-word clause starters: GROUP BY / ORDER BY each open a new line.
    if (
      (lower === 'group' || lower === 'order') &&
      tokens[i + 1]?.type === 'word' &&
      tokens[i + 1].value.toLowerCase() === 'by'
    ) {
      if (line.trim().length > 0) flush()
      line = lower === 'group' ? 'GROUP BY' : 'ORDER BY'
      i++ // consume the `by`
      continue
    }

    if (CLAUSE_KEYWORDS.has(lower)) {
      if (line.trim().length > 0) flush()
      if (lower === 'select') indent = 0
      line = t.value.toUpperCase()
      continue
    }

    append(KEYWORDS.has(lower) ? t.value.toUpperCase() : t.value)
  }
  flush()
  return out.join('\n')
}
