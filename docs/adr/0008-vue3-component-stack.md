# ADR-0008: Vue 3 component stack for OlapAssist Studio

**Status:** Accepted
**Date:** 2026-09-29

## Context

The desktop frontend started as hand-rolled Vue 3 components with no
router, no state management beyond ad-hoc refs, and a `<textarea>` schema
editor. Growing it into a real OLAP client (query console, results grid,
schema workspace, XMLA explorer) required a component strategy. The
realistic alternatives were: (a) migrate to React + Mantine (the
`tauri-react-mantine-vite-template` from awesome-tauri, rich data
components), or (b) stay on Vue 3 and adopt headless/composable libraries
that fit the existing Tailwind + shadcn-vue styling.

## Decision

Stay on **Vue 3** and compose **headless libraries**: TanStack Vue Table
(results grid), Monaco Editor (MDX/YAML editing), Vue Flow (schema
lineage, future), vee-validate + Zod (forms), TanStack Query (server
state), Pinia (client state), Vue Router (views). Styling stays
Tailwind + shadcn-vue.

## Consequences

- **No rewrite**: the working Vue 3 shell, Tauri bindings, and existing
  components keep working; new views plug into the router incrementally.
- **Headless over batteries-included**: TanStack/Monaco bring no CSS
  opinions, so the grid and editor inherit the app theme instead of
  fighting a second design system (the main risk of Mantine/PrimeVue).
- **Cost**: more wiring code per view than a full component suite would
  need (sorting/pagination/export are hand-composed from TanStack
  primitives). Accepted — the app has six views, not sixty.
- **Revisit if**: the app grows a visual query builder or drag-drop
  dashboards where a widget library would pay for itself; `@dnd-kit` and
  `@vue-flow` are already in `package.json` as the seed for that.
