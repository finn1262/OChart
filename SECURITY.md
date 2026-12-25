# Security Policy

OChart is local-first desktop software. It has no server, no account system, no listening sockets, no telemetry and no automatic uploads. This policy covers the repository, the beta and later releases. The detailed threat model and controls are in [docs/security/threat-model.md](docs/security/threat-model.md).

## Supported versions

OChart is in pre-release development. The workspace version is `0.1.0-beta.1`, but **no version has been published or tagged yet**; the first beta release (installer, portable zip and `SHA256SUMS.txt`) is pending the Phase B app integration (issue #23 part 2), the full release gates (`cargo xtask verify`, release checklist) and owner approval. The merged Phase A app shell (#44) runs entirely offline on deterministic demo data and opens no network connections. Until a release exists, security fixes target `main`. Once pre-releases exist, fixes target the latest pre-release and `main`.

## Reporting a vulnerability

Do not report vulnerabilities in public issues, discussions or pull requests.

Use GitHub private vulnerability reporting: open the repository Security tab and choose **Report a vulnerability** (https://github.com/finn1262/OChart/security/advisories/new). Include:

- affected commit or version;
- a clear description of the issue and its impact;
- reproduction steps or a proof of concept;
- any suggested remediation.

Do not include real secrets, API keys, webhook secrets, personal data or third-party confidential data in the report: never paste a real workspace file, crash dump or log containing secrets. We aim to acknowledge reports on a best-effort basis, investigate and coordinate disclosure after a fix is available. Please give us reasonable time to remediate before public disclosure.

## Local data, logs and secrets

- **No telemetry or automatic uploads.** The only outbound traffic is enabled data adapters (keyless public venue feeds, or CSV/JSON import which is offline) and webhooks the user configures. There is no analytics, advertising, crash reporting or update service. **Current state:** the Phase A app shell performs **no network access at all** (demo data only); live venue feeds and webhook delivery are pending Phase B (issue #23 part 2).
- **Local crash logs and optional minidumps (policy; writer pending Phase B, issue #23 part 2).** Policy for the beta and v1: crash logs and optional minidumps are written **only** to a local folder under the per-user app data directory (`%LOCALAPPDATA%\OChart`). They are never uploaded automatically and are never sent anywhere unless the user explicitly attaches them to a report. They must not contain webhook secrets, credentials or other secrets; the user can inspect and delete them at any time. **Current state:** the Phase A app shell (#44) is in the executable, but it does not implement a panic hook or crash-log writer yet; the policy is binding for the beta release and the M8 security pass confirms it once the Phase B wiring lands.
- **Secrets (policy; app-side store pending Phase B, issue #23 part 2).** OChart ships no API keys, accounts or bundled secrets. In tree today: alert rules, persisted alert state, events and delivery logs keep only an opaque `webhook_secret_id`; `ochart-alerts` defines the `SecretStore` trait and a `MemorySecretStore` for tests/headless use only; `ochart-platform-windows` provides the DPAPI helpers `protect_secret`/`unprotect_secret`; alert delivery details are redacted in the alert log (secret replaced by `[redacted]`, control characters removed, length capped; response bodies and URL paths/queries are never logged). **Not implemented yet:** the application's DPAPI-backed `SecretStore` (DPAPI-protected local storage or Windows Credential Manager), the alert/webhook settings UI, alert delivery wiring and app-level log/error/crash redaction are part of **Phase B** (issue #23 part 2). Today no app code implements `SecretStore` and the executable stores no secrets (the Phase A Settings dialog only persists the "alert sound" and "allow local/private webhook endpoints" placeholders in `app-prefs.conf`). Before the beta release the M8 security pass must confirm that wiring and that error reports, logs and crash data redact sensitive fields (tracked in the threat model).
- **Local files.** Workspaces (`workspace`), datasets (`datasets`) and the Phase A UI preferences sidecar (`app-prefs.conf`) live in `%LOCALAPPDATA%\OChart` and are protected by the normal per-user Windows file permissions. Uninstalling keeps user data unless the user confirms removal; silent uninstall keeps it. Corrupt files are quarantined as `workspace.corrupt.<n>.json` rather than deleted.

## In scope

- Application and library code in this repository, including parsers for untrusted input (network frames, CSV/JSON imports, `.ochb` data files, workspace snapshots/journals/import files).
- TLS certificate verification and outbound HTTP/WebSocket behavior (Windows SChannel through `ochart-net`).
- Webhook URL validation (SSRF), request signing and secret handling/redaction.
- Local storage, crash recovery, data-file integrity and installer/uninstaller behavior.
- Supply-chain issues in dependencies allowed by `deny.toml` and the release artifacts.

## Out of scope

- Vulnerabilities in the operating system, GPU driver or other third-party components outside this repository.
- Social engineering and physical access attacks.
- Reports derived only from automated scanners without a concrete, reproducible impact.
- Issues that require modifying the user's own build to compile malicious extension code (v1 extensions are source compiled into the workspace, not loaded at runtime).

## Release integrity

Release artifacts are accompanied by `SHA256SUMS.txt` (SHA-256 of the portable zip and the installer). Verify downloads with `Get-FileHash <file> -Algorithm SHA256`. Tags and GitHub releases are created only by the owner after `cargo xtask verify` passes; no release has been published yet.
