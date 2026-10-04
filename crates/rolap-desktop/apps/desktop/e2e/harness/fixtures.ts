import { RESPONSES } from '../fixtures/tauri-mock'
import { fails } from './ipc'

/**
 * Backend states a journey can start from, by name.
 *
 * Journeys select a state instead of inlining JSON, so a test reads as a
 * situation rather than as a wall of data. A state may extend `populated` to
 * override only what it cares about.
 */
export const FIXTURE_NAMES = [
  'populated',
  'connection-probe-fails',
  'no-databases',
  'database-list-unreadable',
] as const
export type FixtureName = (typeof FIXTURE_NAMES)[number]

export const fixtures: Record<FixtureName, Record<string, unknown>> = {
  populated: { ...RESPONSES },
  'connection-probe-fails': {
    ...RESPONSES,
    xmla_discover: fails('xmla: request to http://127.0.0.1:8081/xmla failed: connection refused'),
  },

  // The databases list is empty. This used to be expressed by poking
  // `localStorage.setItem('olapassist_connections', '[]')` from a test, which was
  // only possible while the store owned a private copy; now the YAML is the
  // source of truth, so "no databases" is a backend state like any other.
  //
  // Reachable in practice only by hand-editing the file: `remove_database`
  // refuses to delete the last entry and `AssistConfig::validate` rejects an
  // empty list on load. Kept because the page still has to render it.
  'no-databases': {
    ...RESPONSES,
    list_databases: { databases: [] },
    get_active_database: undefined,
  },

  // `OlapAssist.yaml` could not be parsed. This is the state that actually
  // matters: it used to render as "No connections configured.", which invites
  // the user to start adding databases to a file that is already broken.
  'database-list-unreadable': {
    ...RESPONSES,
    list_databases: fails('cannot read OlapAssist.yaml: invalid type at line 4'),
  },
}

export function withFixture(
  fixture: FixtureName,
  overrides: Record<string, unknown>,
): Record<string, unknown> {
  return { ...fixtures[fixture], ...overrides }
}
