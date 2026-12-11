import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  CAPABILITY_MATRIX,
  PRICING_PLANS,
  computePlanTotal,
  defaultCommunitySnapshot,
  editionBadgeLabel,
  filterCapabilities,
  isEngineUnlocked,
  parsePreviewLicenseInput,
  requiredPlanForEngine,
} from './licensing.ts'

test('pricing catalog offers Community ($0), Pro ($19/$24), Enterprise ($39/$49)', () => {
  assert.equal(PRICING_PLANS.length, 3)
  const [comm, pro, ent] = PRICING_PLANS
  assert.equal(comm.annualPerUserUsd, 0)
  assert.equal(comm.monthlyPerUserUsd, 0)
  assert.equal(pro.annualPerUserUsd, 19)
  assert.equal(pro.monthlyPerUserUsd, 24)
  assert.equal(pro.annualDiscountPct, 21)
  assert.equal(ent.annualPerUserUsd, 39)
  assert.equal(ent.monthlyPerUserUsd, 49)

  const pro5 = computePlanTotal('pro', 'annual', 5)
  assert.equal(pro5.monthlyTotal, 95)
  assert.equal(pro5.annualTotal, 1140)

  const ent10 = computePlanTotal('enterprise', 'monthly', 10)
  assert.equal(ent10.monthlyTotal, 490)
})

test('ClickHouse stays free forever while paid engines require Pro or Enterprise', () => {
  const community = defaultCommunitySnapshot()
  assert.equal(community.clickhouse_free_forever, true)
  assert.equal(isEngineUnlocked(community, 'clickhouse'), true)
  assert.equal(isEngineUnlocked(community, 'ClickHouse'), true)
  assert.equal(isEngineUnlocked(community, 'doris'), false)
  assert.equal(isEngineUnlocked(community, 'starrocks'), false)
  assert.equal(isEngineUnlocked(community, 'duckdb'), false)
  assert.equal(isEngineUnlocked(community, 'iceberg_rest'), false)

  assert.equal(requiredPlanForEngine('clickhouse'), 'community')
  assert.equal(requiredPlanForEngine('starrocks'), 'pro')
  assert.equal(requiredPlanForEngine('doris'), 'pro')
  assert.equal(requiredPlanForEngine('duckdb'), 'pro')
  assert.equal(requiredPlanForEngine('iceberg_rest'), 'enterprise')

  const trialSnap = {
    ...community,
    edition: 'pro' as const,
    is_trial: true,
    trial_days_remaining: 14,
    trial_eligible: false,
    unlocked_engines: ['clickhouse', 'doris', 'starrocks', 'duckdb', 'iceberg_rest'],
  }
  assert.equal(isEngineUnlocked(trialSnap, 'starrocks'), true)
  assert.equal(isEngineUnlocked(trialSnap, 'iceberg_rest'), true)
  assert.equal(editionBadgeLabel(trialSnap), '14-Day Trial (14d left)')
})

test('capability matrix filters by category chip and text search', () => {
  const allGroups = filterCapabilities('all', '')
  const totalRows = allGroups.reduce((sum, g) => sum + g.rows.length, 0)
  assert.equal(totalRows, CAPABILITY_MATRIX.length)

  const flightGroups = filterCapabilities('all', 'Flight SQL')
  assert.equal(flightGroups.length, 1)
  assert.equal(flightGroups[0].rows[0].id, 'powerbi-flightsql')

  const engineGroups = filterCapabilities('engines', 'Iceberg')
  assert.equal(engineGroups.length, 1)
  assert.equal(engineGroups[0].rows[0].enterprise, 'check')
})

test('preview license parser rejects placeholder keys, nested JSON, and malformed inputs', () => {
  assert.throws(() => parsePreviewLicenseInput('OLAP-PRO-XXXX-XXXX-XXXX-XXXX'))
  assert.throws(() => parsePreviewLicenseInput('OLAP-PRO-0000-0000-0000-0000'))
  assert.throws(() => parsePreviewLicenseInput('{}'))
  assert.throws(() => parsePreviewLicenseInput('{"license_key":"{\\"license_key\\":\\"x\\"}"}'))

  const pro = parsePreviewLicenseInput('OLAP-PRO-S005-ACME-2026-AB12')
  assert.equal(pro.kind, 'paid')
  if (pro.kind === 'paid') {
    assert.equal(pro.edition, 'pro')
    assert.equal(pro.maskedKey, 'OLAP-PRO-****-****-AB12')
  }

  const trial = parsePreviewLicenseInput('OLAP-TRIAL-TEAM-EVAL-2026-CD34')
  assert.equal(trial.kind, 'trial')
})
