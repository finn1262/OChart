# O-Chart

Open-source, local-first cross-platform charting workstation built with Electron and strict TypeScript.

> Rebuild in progress: see [docs/PLAN.md](docs/PLAN.md) for architecture, milestones and verification.

## Quick start

```bash
npm ci
npm run check
npm run dev
```

- Dark mode only, own O-Chart identity.
- `contextIsolation` and `sandbox` on, `nodeIntegration` off, CSP `connect-src 'none'`.
- Keyless public data sources; no bundled API keys or secrets.

## Licence

AGPL-3.0-only. See [LICENSE](LICENSE).