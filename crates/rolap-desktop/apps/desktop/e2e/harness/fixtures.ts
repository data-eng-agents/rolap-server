import { RESPONSES } from '../fixtures/tauri-mock'
import { fails } from './ipc'

/**
 * Backend states a journey can start from, by name.
 *
 * Journeys select a state instead of inlining JSON, so a test reads as a
 * situation rather than as a wall of data. A state may extend `populated` to
 * override only what it cares about.
 */
export const FIXTURE_NAMES = ['populated', 'connection-probe-fails'] as const
export type FixtureName = (typeof FIXTURE_NAMES)[number]

export const fixtures: Record<FixtureName, Record<string, unknown>> = {
  populated: { ...RESPONSES },
  'connection-probe-fails': {
    ...RESPONSES,
    xmla_discover: fails('xmla: request to http://127.0.0.1:8081/xmla failed: connection refused'),
  },
}

export function withFixture(
  fixture: FixtureName,
  overrides: Record<string, unknown>,
): Record<string, unknown> {
  return { ...fixtures[fixture], ...overrides }
}
