# ADR-0001: OLAP IR (not the MDX parser or SQL generator) is the architectural center

**Status:** Accepted
**Date:** 2026-09-23

## Context

An earlier framing of this project treated "parse MDX, translate to SQL"
as the core problem — the MDX parser and the SQL generator as the two
pieces that matter, with everything else (security, caching, governance)
as peripheral concerns bolted on afterward. That framing has a specific
failure mode: row-level security predicates end up implemented wherever is
convenient at the time (often the SQL-generation layer, since that's where
"add a WHERE clause" is easiest), which creates a hole — a `WITH MEMBER`
calculated measure can be constructed to reconstruct restricted values by
computing around a predicate that was only ever applied to the base query.

## Decision

The **OLAP IR** (multidimensional query shape — `CubeScan`, `MemberSet`,
`CalculatedMember`, `TopK`) is the architectural center, not the MDX
parser and not the SQL generator. Role-based security predicates are
injected into the OLAP IR, before it's lowered to the Relational IR that
`rolap-sql` compiles into backend SQL. See `docs/ARCHITECTURE.md §3.3`.

## Consequences

- Security predicate injection has exactly one place it can happen
  (`rolap-ir`), which is checkable and reviewable, rather than something
  that could plausibly be added at three different layers depending on who
  wrote which patch.
- `rolap-mdx` and `rolap-sql` become straightforwardly swappable/extensible
  around a stable IR contract, instead of the grammar and the dialect
  compiler being tangled together.
- It costs more up front: the OLAP IR/Relational IR split has to be
  designed and gotten right (`docs/ROADMAP.md` Phase 0–2) before a single
  end-to-end query can run, which is slower to a first demo than a
  parser-straight-to-SQL prototype would be.
- `CONTRIBUTING.md` states this as a hard rule for contributors: don't add
  row-security filtering at the SQL-generation layer.
