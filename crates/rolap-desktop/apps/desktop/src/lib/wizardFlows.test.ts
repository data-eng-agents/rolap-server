import assert from 'node:assert/strict'
import { describe, it } from 'node:test'

import { validateWizardDraft } from './cubeWizard.ts'
import {
  applyCubeStarterTemplate,
  buildDraftForEngine,
  buildStarterQueriesForCube,
  computeOnboardingSteps,
  CONNECTION_ENGINE_CATALOG,
  CUBE_STARTER_TEMPLATES,
  validateConnectionDraft,
} from './wizardFlows.ts'

describe('wizardFlows', () => {
  it('generates non-colliding connection drafts with engine-specific defaults', () => {
    assert.equal(CONNECTION_ENGINE_CATALOG.length, 5)
    const ch1 = buildDraftForEngine('clickhouse', ['ClickHouse Local'])
    assert.equal(ch1.name, 'ClickHouse Local 2')
    assert.equal(ch1.port, 9000)

    const ice = buildDraftForEngine('iceberg_rest')
    assert.equal(ice.type, 'iceberg_rest')
    assert.ok(ice.options.catalog_uri.includes('8181'))
  })

  it('validates connection drafts and warns on Windows ClickHouse localhost trap', () => {
    const ch = buildDraftForEngine('clickhouse')
    ch.host = 'localhost'
    const res = validateConnectionDraft(ch)
    assert.equal(res.valid, true)
    assert.equal(res.warnings.length, 1)
    assert.ok(res.warnings[0].includes('127.0.0.1'))

    const ice = buildDraftForEngine('iceberg_rest')
    ice.options.catalog_uri = ''
    const badIce = validateConnectionDraft(ice)
    assert.equal(badIce.valid, false)
    assert.ok(badIce.errors[0].includes('Catalog URI'))

    ch.options.s3_secret_key = 'raw-secret'
    assert.equal(validateConnectionDraft(ch).valid, false)
  })

  it('produces starter cube templates that all pass validateWizardDraft', () => {
    for (const tpl of CUBE_STARTER_TEMPLATES) {
      const draft = applyCubeStarterTemplate(tpl.id, 'my_source')
      assert.equal(draft.datasource, 'my_source')
      const check = validateWizardDraft(draft)
      assert.equal(
        check.valid,
        true,
        `${tpl.id} must pass validation: ${check.errors.join('; ')}`,
      )
    }
  })

  it('computes onboarding progress accurately across empty, partial, and complete workspaces', () => {
    const empty = computeOnboardingSteps({
      serverConnected: false,
      databaseCount: 0,
      cubeCount: 0,
      queryCount: 0,
    })
    assert.equal(empty.completedCount, 0)
    assert.equal(empty.progressPercent, 0)
    assert.equal(empty.steps[0].status, 'current')
    assert.equal(empty.steps[1].status, 'upcoming')

    const partial = computeOnboardingSteps({
      serverConnected: true,
      databaseCount: 1,
      cubeCount: 2,
      queryCount: 0,
    })
    assert.equal(partial.completedCount, 2)
    assert.equal(partial.progressPercent, 50)
    assert.equal(partial.steps[2].status, 'current')

    const done = computeOnboardingSteps({
      serverConnected: true,
      databaseCount: 1,
      cubeCount: 1,
      queryCount: 3,
    })
    assert.equal(done.allComplete, true)
    assert.equal(done.progressPercent, 100)
  })

  it('builds dynamic starter MDX queries from any active CubeMeta and falls back cleanly', () => {
    const fallback = buildStarterQueriesForCube(null)
    assert.equal(fallback.length, 3)
    assert.ok(fallback[0].mdx.includes('FROM [Sales]'))

    const custom = buildStarterQueriesForCube({
      name: 'OrdersWide',
      fact_table: 'sales.orders',
      grain: 'order',
      measures: [
        { name: 'Helper Raw', aggregation: 'sum', hidden: true },
        { name: 'Revenue', aggregation: 'sum' },
        { name: 'Order Count', aggregation: 'count_distinct' },
      ],
      dimensions: [
        {
          name: 'Order Date',
          hierarchies: [{ name: 'Calendar', levels: [{ name: 'Year' }] }],
        },
        {
          name: 'Channel',
          hierarchies: [{ name: 'Channel', levels: [{ name: 'Sales Channel' }] }],
        },
      ],
    })

    assert.equal(custom.length, 3)
    assert.ok(custom[0].mdx.includes('[Measures].[Revenue]'))
    assert.ok(custom[0].mdx.includes('[Order Date].[Calendar].[Year].Members'))
    assert.ok(!custom[0].mdx.includes('Helper Raw'))
    assert.ok(custom[1].mdx.includes('[Channel].[Sales Channel].Members'))
    assert.ok(custom[1].mdx.includes('FROM [OrdersWide]'))
  })
})
