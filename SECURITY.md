# Security Policy

## Reporting

Report vulnerabilities privately through GitHub's "Report a vulnerability" form for this repository. Do not open public issues for security problems.

## Security model

- Electron renderer runs with `contextIsolation: true`, `sandbox: true`, `nodeIntegration: false`, `webSecurity: true`.
- CSP sets `connect-src 'self' ochart:` scoped to the dedicated `ochart://renderer/` custom scheme (bundled WASM assets only; `file://` and external hosts blocked); all network traffic is proxied and host-allowlisted in the main process.
- The `contextBridge` API is narrow and frozen; IPC verifies sender identity and validates payloads.
- Workspace files are versioned and checksummed; corrupt records are quarantined.
- User indicator scripts execute in WASM sandboxes with no filesystem or network host functions (see [ADR 0005](docs/adr/0005-script-sandbox.md)).

## Privacy

No telemetry, analytics, ads or automatic uploads. Crash information and workspace files stay local.