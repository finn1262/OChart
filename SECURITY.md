# Security Policy

OChart is local-first desktop software. It has no server, no account system, no listening sockets, no telemetry and no automatic uploads. This policy covers the repository, the beta and later releases. The detailed threat model and controls are in [docs/security/threat-model.md](docs/security/threat-model.md).

## Supported versions

OChart is in pre-release development. The workspace version is `0.1.0-beta.1`, but **no version has been tagged, released or published yet**; the first beta release (installer, portable zip and `SHA256SUMS.txt`) is owner-gated after the remaining M8/M9 checks in [docs/testing.md](docs/testing.md) are recorded. The merged desktop app implements the M0-M8 surface, including live keyless venue feeds, signed webhook delivery and local-only crash logs. Until a release exists, security fixes target `main`. Once pre-releases exist, fixes target the latest pre-release and `main`.

## Reporting a vulnerability

Do not report vulnerabilities in public issues, discussions or pull requests.

Use GitHub private vulnerability reporting: open the repository Security tab and choose **Report a vulnerability** (https://github.com/finn1262/OChart/security/advisories/new). Include:

- affected commit or version;
- a clear description of the issue and its impact;
- reproduction steps or a proof of concept;
- any suggested remediation.

Do not include real secrets, API keys, webhook secrets, personal data or third-party confidential data in the report: never paste a real workspace file, crash dump or log containing secrets. We aim to acknowledge reports on a best-effort basis, investigate and coordinate disclosure after a fix is available. Please give us reasonable time to remediate before public disclosure.

## Local data, logs and secrets

- **No telemetry or automatic uploads.** There is no analytics, advertising, crash reporting or update service. Outbound traffic happens only when the user (a) selects one of the seven keyless public venue feeds (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit), which connects directly from the user's PC to that venue's public REST/WebSocket endpoints, or (b) saves an alert rule with a webhook URL, which sends signed POSTs only when that rule triggers. The demo workspace, CSV/JSON import, replay, `ochart --smoke` and the app shell itself make no network connections. Live feeds are for the user's private local instance only; venue terms, attribution and rate limits apply.
- **Local crash and error logs (implemented, local-only).** The desktop app installs a panic hook that writes a sanitized text crash log only under `%LOCALAPPDATA%\OChart\logs` (`crash-YYYYMMDD-HHMMSS-mmm.log`), plus sanitized non-fatal error lines in `logs\errors.log` (for example a GUI startup or UIA attach failure). Logs contain the UTC timestamp, app version, thread name, panic location and sanitized message. Credential-looking fragments (`secret`, `token`, `password`, `passwd`, `api_key`/`apikey`, `authorization`, `webhook`) are replaced with `[redacted]` in unquoted, quoted, spaced and JSON key/value forms; control characters are removed and absolute Windows paths are replaced with `[path]`. Environment variables, command-line arguments, file contents, market data and secrets are never recorded. Logs are **never uploaded automatically** and can be inspected or deleted by the user at any time. No optional minidump writer exists in this build (text logs only).
- **Secrets.** OChart ships no API keys, accounts or bundled secrets. Alert rules and persisted alert state keep only an opaque `webhook_secret_id`; the app's DPAPI-backed `DpapiSecretStore` encrypts the signing secret with current-user Windows DPAPI (no UI prompt) and writes the blob atomically to `%LOCALAPPDATA%\OChart\secrets\<id>.bin`. Plaintext secrets are never stored in the workspace document, `alert-state.json`, exports, history logs, notifications, semantics/UIA `Value` or error messages; the masked editor draft is redacted from `Debug` and cleared on close. Alert delivery details in the history log are redacted (secret occurrences replaced with `[redacted]`, control characters removed, length capped; webhook URLs, URL paths/queries and response bodies are never logged). The webhook URL itself is user configuration stored in `alert-state.json` and mirrored on the rule, so avoid putting tokens in its query string. `MemorySecretStore` exists only for tests/headless harnesses.
- **Local files.** Workspaces (`workspace\workspace.json`, `.bak`, `journal.jsonl`, `app-prefs.conf`, `alert-state.json`), DPAPI blobs (`secrets\`), datasets (`datasets\`), logs (`logs\`) and UI preferences live in `%LOCALAPPDATA%\OChart` and are protected by normal per-user Windows file permissions. Corrupt workspace and alert-state files are quarantined (for example `workspace.corrupt.<n>.json`, `alert-state.json.corrupt`) rather than deleted. Uninstall removes program files and keeps user data unless the user confirms removal; silent uninstall keeps user data.
- **Keyless data policy.** No real venue payloads or market data are committed to the repository. Deterministic tests use synthetic provider-shaped fixtures and local mock servers; live venue smoke tests are opt-in and outside the gate. See [docs/data-sources.md](docs/data-sources.md) and ADR 0004.

## In scope

- Application and library code in this repository, including parsers for untrusted input (network frames, CSV/JSON imports, `.ochb` data files, workspace snapshots/journals/import files, alert-state files).
- TLS certificate verification and outbound HTTP/WebSocket behavior (Windows SChannel through `ochart-net`).
- Webhook URL validation (SSRF), request signing and secret handling/redaction.
- Local storage, crash/error logs, crash recovery, data-file integrity and installer/uninstaller behavior.
- Supply-chain issues in dependencies allowed by `deny.toml` and the release artifacts.

## Out of scope

- Vulnerabilities in the operating system, GPU driver or other third-party components outside this repository.
- Social engineering and physical access attacks.
- Reports derived only from automated scanners without a concrete, reproducible impact.
- Issues that require modifying the user's own build to compile malicious extension code (v1 extensions are source compiled into the workspace, not loaded at runtime).

## Remaining security verification before public beta/v1.0

The automated gates, local silent installer test and local reference-machine verification are recorded in [docs/testing.md](docs/testing.md). The following are **not yet done** and stay open until recorded: clean Windows 10 22H2 and Windows 11 VM installer/portable/uninstall checks; a manual inspection of real crash/error logs for secrets and paths; a 1-hour live soak on each wave-1 venue; manual Narrator/Accessibility Insights pass; and the M9 public beta period (at least 2 weeks and at least 5 external reports).

## Release integrity

Release artifacts are accompanied by `SHA256SUMS.txt` (SHA-256 of the portable zip and the installer). Verify downloads with `Get-FileHash <file> -Algorithm SHA256`. Tags and GitHub releases are created only by the owner after the release checklist passes; **no release has been published yet**.
