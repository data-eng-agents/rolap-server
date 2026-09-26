# ADR-0004: test-workspace stays the live Step-0 environment; the workspace member holds only server-diff tests

**Status:** Accepted
**Date:** 2026-09-26

## Context

Two harnesses exist: `test-workspace/` (standalone companion crate,
live and green — compose stack, 20 passing tests, 9 golden files, MDX
seed corpus, Excel workbook) and `crates/rolap-test-harness/` (workspace
member stub with the `capture_*`/`compat_*` design, compiling but never
run against a live stack). They differ in ports (8080/3306/8123/9000 vs
8080/3307/8124/9001), crate shape, and test naming. Merging them now
would force re-verifying the whole green stack for zero Phase-1 gain,
and the `compat_*` half cannot be validated until `rolap-server`
implements `/xmla` (Phase 2/3).

## Decision

`test-workspace/` remains the single live Step-0/Phase-0 environment
through Phase 2. `crates/rolap-test-harness` stays a thin workspace
member: smoke/placeholder tests only, no duplicated fixtures. New seed
`.mdx` cases go only in `test-workspace/tests/mdx/` (labeled `# seed`);
the scaffold's 9 stub corpus files stay frozen until consolidation.
Revisit before Phase 3, when `compat_*` server-diff tests need a final
home.

## Consequences

- No duplicated fixtures to drift: root `docker/`, `sample-data/`,
  `emondrian-config/`, `tests/compat_corpus/` stay frozen stubs (see
  `AGENTS.md`), and all environment fixes land in `test-workspace/`.
- The workspace member's `capture_*` tests remain unrunnable until the
  scaffold compose stack is built out (Step 0.1–0.3); that work is
  explicitly deferred, not forgotten — `crates/rolap-test-harness/PLAN.md`
  still describes it.
- If Phase 3 shows the split costs more than it saves (e.g. corpus
  changes needed in two places), supersede this ADR with a merge plan —
  do not silently duplicate the corpus.
