# Contributing to O-Chart

O-Chart is an Electron + strict TypeScript desktop charting workstation (AGPL-3.0-only).

## Workflow

1. Open a GitHub Issue describing the change and its acceptance criteria.
2. Create one branch per issue from `main`: `type/<issue>-<short-slug>`.
3. Implement with strict TypeScript, tests and docs in the same change.
4. Run `npm run check` locally (lint, typecheck, Vitest, licence audit, secret scan, build).
5. Open a Pull Request linking the issue (`Closes #N`) and record real gate results.
6. An independent reviewer reviews the diff; merge only when CI is green.

## Style

- Strict TypeScript (`strict`, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`), ESLint clean.
- Clean module boundaries: `shared`, `main`, `data`, `chart`, `indicators`, `ui`, `renderer`.
- No Node APIs in renderer-side modules; all network and disk access goes through the narrow `contextBridge` IPC.
- No secrets or real venue market data in fixtures or commits.

## Licence

By contributing you agree that your contribution is licensed under AGPL-3.0-only (DCO sign-off via `git commit -s`).