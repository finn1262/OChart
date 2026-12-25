# OChart threat model

> **Status:** M8 security and privacy pass (issue #27, PR #43; synced with the merged Phase A app shell, PR #44), 2026-12-26. This document describes the trust boundaries and security controls targeted for OChart `0.1.0-beta.1`. Two labels are used throughout:
>
> - **In tree** - the control exists in the code on this branch (merged crates from `main`, including the Phase A app shell #44, plus this PR's docs/packaging) and is covered by the named tests/gates.
> - **Pending Phase B (issue #23 part 2)** - the control is a **binding requirement for the beta release** but is **not implemented yet**. The Phase A app shell (#44) ships the native window, demo workspace/chart, watchlist, 1/2/4-pane layouts, session drawings, Settings, command palette, Import dialog (CSV/JSON to `.ochb` dataset), workspace autosave/journal/recovery and `--smoke`, and performs **no network access and no secret storage**. Studies UI, drawing persistence, alert/webhook delivery (including the app-side DPAPI-backed `SecretStore`), replay UI, live venue feeds, exports and the crash-log writer belong to Phase B. Pending items describe target behaviour, not current behaviour, and must be confirmed in the M8 security pass before the beta release.
>
> Nothing in this repository has been released or tagged yet.

OChart is a local-first native Windows desktop application. It has **no server, no accounts, no listening sockets, no telemetry and no automatic uploads**. This removes whole classes of threats (account takeover, server-side multi-tenancy, hosted data redistribution) and concentrates the remaining risk in untrusted input files, untrusted network data, outbound webhook requests, and local secret/log handling.

## 1. Assets

| Asset | Why it matters | Where it lives |
|---|---|---|
| Workspace data | Watchlists, layouts, studies, drawings, alert rules, imported dataset metadata. Losing or corrupting it breaks user trust. | `%LOCALAPPDATA%\OChart\workspace` (snapshot + journal), `.ochb` dataset files |
| Webhook secrets | Possession lets someone sign requests that look like they came from the user's OChart. | Target: DPAPI-encrypted local configuration / Windows Credential Manager through the app's DPAPI-backed `SecretStore` (**pending Phase B, issue #23 part 2**). In tree today only the `SecretStore` trait, `MemorySecretStore` (tests/headless) and the DPAPI `protect_secret`/`unprotect_secret` helpers exist; no secret store is wired into an app yet. Never in the workspace document or alerts state. |
| Local host and LAN | A webhook feature that can be pointed at arbitrary URLs could be abused for SSRF against the user's machine or network. | Outbound HTTP from `ochart-net` |
| Integrity of the binary and its data | A malicious payload must not achieve code execution or crash the app. | `ochart.exe`, parsers, update-free distribution |
| Privacy of user activity | Charts watched, alerts configured, webhook URLs. | Local files only; no telemetry |

## 2. Trust boundaries and attacker model

| Boundary | Untrusted input | Attacker capability |
|---|---|---|
| B1 File import | CSV/JSON OHLCV files, imported workspace JSON, external `.ochb` files | Can craft arbitrary bytes, huge files, pathological rows, reserved device names, workspace bombs |
| B2 Persistent state | `workspace.json`, `workspace.json.bak`, `journal.jsonl`, alerts state JSON, datasets | Can be corrupted by a crash, disk fault, or edited by another local process/user |
| B3 Network ingest | HTTP responses and WebSocket frames from keyless public venues | A malicious or compromised endpoint, MITM without valid TLS, malformed/huge/fragmented frames |
| B4 Webhook egress | User-configured webhook URLs, DNS answers, remote responses | A user tricked into adding a URL, a malicious DNS resolver (rebinding), a hostile webhook receiver |
| B5 Local secrets and logs | Env vars, secret store, alert delivery logs, crash logs | Another local user/process reading unprotected files; accidental secret echo into logs or bug reports |
| B6 Supply chain | Third-party crates, build tools | A malicious or vulnerable dependency, license contamination |

Out of scope: an attacker with administrator rights or physical access to the unlocked machine, OS/GPU driver vulnerabilities, and users deliberately compiling untrusted Rust code into their own build (v1 extensions are source compiled into the binary, not loaded at runtime).

## 3. Controls by boundary

### B1 Untrusted files (in tree: `ochart-data`, `ochart-storage`)

- **CSV/JSON import (`ochart-data`, see [docs/data-format.md](../data-format.md)):** streaming row parser with explicit limits: `MAX_IMPORT_BYTES = 512 MiB`, `MAX_LINE_BYTES = 1 MiB`, `DEFAULT_MAX_IMPORT_ROWS = 1_000_000` (configurable, exceeding returns `TooManyRows`). Every value is validated before it becomes a `ClosedBar` (finite OHLCV, consistent high/low ranges, non-negative volume); bad rows are skipped with line number and reason and reported in `ImportReport`. A malformed structure, missing columns, duplicate mapping or non-UTF-8 input returns an explicit `ImportError`; nothing is indexed unchecked and nothing panics. Imports poll a cancellation flag before every row and return no partial result when cancelled. Dataset names are restricted to safe file stems, reject reserved Windows device names (including `CON.x` style) and are written atomically (temp file + rename).
- **Workspace document validation (`ochart-storage`, see [docs/storage.md](../storage.md)):** the document size is capped at 16 MiB compact JSON; identifiers, names, symbols, timezones, paths and free text are validated against strict character/length rules; collection caps bound every array (for example 64 layouts, 20,000 drawings, 1,000 alerts); dataset paths must be relative, `/`-separated, with no `..`, backslash, colon or drive. Validation collects at most 64 issues with JSON paths and truncates untrusted strings in messages.
- **Workspace import/export (`ochart-storage`):** import enforces `MAX_IMPORT_FILE_BYTES = 32 MiB` (file length checked before reading), migrates, validates and requires the compact document to fit 16 MiB; `Replace` and `Merge` both validate the resulting document. Exports are plain schema-version documents without envelopes.

### B2 Persistent state, snapshots, journal and recovery (in tree: `ochart-storage`)

- **Newer files are never modified:** `WorkspaceStore::open` aborts before quarantining or cleanup when it sees an unsupported schema/format version in a snapshot, backup or journal record.
- **Recovery is non-destructive:** corrupt snapshots/backups are renamed to `workspace.corrupt.<n>.json` and never deleted; corrupt journal records are discarded, counted, summarised in one bounded warning and the pre-repair journal is copied to a quarantine slot first. Cleanup removes only leftover `*.tmp` files. Warnings are bounded (64 × 512 bytes); untrusted details are cut to a 160-byte preview.
- **Verification:** crash-injection tests at every save/recovery point, truncated/corrupt/oversized/out-of-order journal records, corrupt snapshot fallback to `.bak`, quarantine tests, migration tests (v0 draft -> v1), export/import round trips.

### B3 Malformed network frames and outbound HTTP/WebSocket (in tree: `ochart-net`, `ochart-adapters`)

- **Runtime status:** the Phase A app shell performs **no network access** (deterministic demo data only; live feeds are pending Phase B). The protocol clients and venue adapters below are merged and tested at crate level and are the code path Phase B wires into the app.
- **TLS:** all HTTPS/WSS connections verify the server certificate and host name through Windows SChannel (the approved TLS foundation); certificate verification is always on and cannot be disabled by configuration. There is no plaintext fallback for `https`/`wss` URLs.
- **Own protocol clients:** HTTP/1.1 and RFC 6455 WebSocket are implemented in `ochart-net` (see [docs/adapters.md](../adapters.md)). Handshakes are validated (status 101 plus `Sec-WebSocket-Accept` computed from the key with our own SHA-1 + base64); client frames are masked; fragmented messages are reassembled; ping/close handling is explicit. Frame payloads are bounded (default 4 MiB, configurable) and oversized frames return an error. HTTP response bodies are size-capped, redirects are bounded by `max_redirects` (zero for webhooks), requests have timeouts, and cancellation is cooperative. Header and URL parsing reject malformed authorities, invalid ports, whitespace, control characters and backslashes.
- **Venue adapters (`ochart-adapters`):** treat every payload as untrusted; parse defensively with explicit errors, never panic; enforce documented depth/bar caps and self-imposed client rate limits with one failing venue isolated from others. Tests use only synthetic provider-shaped payloads and local mock servers (ADR 0004); live smoke tests are opt-in, outside the gate, and their output is never committed. The Phase A app shell does not connect the adapters yet (About lists them as notices only).
- **No listening sockets:** OChart never opens a TCP/UDP listener. When live feeds and webhooks are wired in Phase B, all network activity will be outbound client connections to enabled data adapters and user-configured webhooks.
- **Verification:** `ochart-net` unit tests over local `TcpListener` mock servers (chunked/content-length/redirect/oversize/timeout/cancel; WS handshake/frame/fragment/ping/close/oversize), adapter fixture tests, opt-in live smoke.

### B4 Webhook SSRF and delivery (in tree: `ochart-alerts`; see [docs/alerts.md](../alerts.md))

| Control | Behaviour |
|---|---|
| Scheme | Only `http` and `https` (case-insensitive); `ws`, `wss`, `ftp`, `file` and schemes without `://` are rejected. |
| Userinfo | Rejected outright, including `https://public.example@127.0.0.1/` tricks; userinfo is never stored or sent. |
| Syntax | Parsed with `ochart_net::Url::parse`; URLs over 2048 bytes, whitespace/control characters and malformed hosts are rejected. |
| Address check | Immediately before **every** attempt: IP literals are classified directly and host names are resolved (`ToSocketAddrs`) — every resolved address must be public unicast. Blocked: unspecified, loopback, private, CGNAT/shared, link-local, documentation, unique-local, multicast, broadcast and reserved ranges, for IPv4, IPv6 and IPv4-mapped/compatible/NAT64 forms. |
| Local endpoints | `allow_local` defaults to `false`; the explicit application setting "allow local webhook endpoints" is required for `127.0.0.1`/LAN receivers, and scheme/userinfo/syntax checks still apply. |
| Redirects | Refused (`max_redirects = 0`); a 3xx with `Location` is recorded as blocked and not followed. |
| Timeouts & retries | 10 s per attempt, at most 3 attempts, exponential backoff (base 500 ms) capped at 8 s, response body cap 64 KiB (never logged), exactly one HTTP request per logged attempt (fresh client per attempt so a hidden pool retry cannot duplicate a POST). Retries only for transport failures and 5xx. |
| Signing | `X-OChart-Timestamp` (attempt start, UTC ms) + `X-OChart-Signature: sha256=<hex HMAC-SHA-256(secret, timestamp_ascii || body_bytes)>`; payloads never contain the URL, secret, response data or account data. |
| Error text | Error messages never echo the URL path or query string. |

**Residual risk (documented, accepted):** DNS rebinding TOCTOU. Validation resolves the host immediately before each attempt, but `ochart-net` resolves it again when opening the TCP connection; a malicious resolver could answer public during validation and private at connect time. Redirects are refused, TLS binds to the host name, every retry re-validates, and local endpoints are blocked by default. The remaining window is accepted and tracked in docs/alerts.md.

### B5 Local secrets, redaction, logs and crash data

**Secrets policy (binding for the beta) and current state:**

- **No bundled secrets (in tree):** no API keys, accounts or tokens ship with the binary. Wave-1 venues are keyless public feeds (ADR 0004). Future BYOK keys come from environment variables or user configuration only.
- **Webhook secrets - in tree today:** alert rules and alert state persist only an opaque `webhook_secret_id`; secret values never enter the workspace document, `AlertState`, events, log entries or error messages. `ochart-alerts` defines the `SecretStore::get_secret(id) -> Option<String>` trait and ships `MemorySecretStore` for tests/headless use only (its `Debug` output lists ids only). `ochart-platform-windows` provides the DPAPI helpers `protect_secret`/`unprotect_secret` (in tree: `CryptProtectData`/`CryptUnprotectData` with `CRYPTPROTECT_UI_FORBIDDEN`, no prompts, empty input rejected, tampered ciphertext errors cleanly).
- **Webhook secrets - not implemented yet (pending Phase B, issue #23 part 2):** the application's DPAPI-backed `SecretStore` implementation, the alert/webhook settings UI for entering/storing webhook secrets, and the wiring that resolves a secret id at delivery time with that store. Today no app code implements `SecretStore` and the executable stores no secrets; the Phase A Settings dialog only persists the "alert sound" and "allow local/private webhook endpoints" placeholders in `app-prefs.conf`. Before the beta release this wiring must exist and the M8 security pass must confirm it; until then DPAPI-backed secret storage is **target behaviour only**.
- **Redaction - in tree (`ochart-alerts`):** delivery details stored in the alert log have every occurrence of the secret replaced with `[redacted]`, control characters removed and text truncated to 240 bytes on a UTF-8 boundary. Response bodies are never read into the log. `AlertEvent`'s `Debug` prints `<configured>` instead of the webhook URL, and alert error/delivery-log strings never include the URL path or query string.
- **Redaction - pending Phase B (issue #23 part 2):** app-level logs, the crash-log writer and error dialogs must never include secrets, webhook URLs with query strings or other sensitive fields; this is part of the Phase B wiring and is verified in the M8 security pass. (Phase A stores no secrets; its Import/About/recovery dialogs show dataset/file errors and diagnostics without secrets.)
- **Caveat:** the webhook URL itself is user configuration stored on the rule, so query-string tokens in a URL would be persisted and shown in rule settings; prefer the secret store for credentials and avoid tokens in URLs.
- **Repository hygiene (in tree):** `.gitignore` excludes `.env*`, `*.pem`, `*.key`, `*.p12`, `secrets/`; `.env.example` keeps empty placeholders; gitleaks runs in `cargo xtask check` with `.gitleaks.toml`; issues/PRs are public and must never contain secrets or private data.

**Local logs, crash logs, privacy and no telemetry:**

- **Policy (binding for the beta and v1):** OChart has **no telemetry, analytics, trackers, ads or automatic uploads**. The only outbound traffic is enabled data adapters and user-configured webhooks. Crash logs and optional minidumps are written **only** to a local folder under the per-user app data directory (`%LOCALAPPDATA%\OChart`, for example `logs/` and `crashes/`); they are **never uploaded automatically** and are never sent anywhere unless the user explicitly attaches them to a report. Local logs must not contain secrets, webhook secrets, full webhook URLs with query strings, or imported market data beyond bounded diagnostics. Log locations and retention are documented for the user; the user can delete them at any time. No listening sockets, no local web server, no auto-update service and no cloud sync in v1.
- **Current state:** the policy is fixed by AGENTS.md section 6, SECURITY.md and the approved plan. The platform layer provides `app_data_dir()` -> `%LOCALAPPDATA%\OChart` (in tree), and the Phase A app shell (#44) persists `workspace/` (snapshot, backup, journal, `app-prefs.conf`) and `datasets/` there; the About > **Copy diagnostics** action copies only version, renderer, theme, timezone, DPI, viewport, layout, active pane and schema version (no secrets, paths or market data). The panic hook / crash-log writer, its local-only folder layout and retention are **pending Phase B (issue #23 part 2)**; this section will be updated with file names and retention once that lands.

### B6 Supply chain and dependencies (in tree)

- Runtime dependencies are limited to the D8 foundation allowlist (`windows` 0.101.0, `serde`/`serde_json`, TLS via SChannel, own SHA-256/HMAC in `ochart-storage`). No charting, UI, windowing, async-runtime, webview or scripting crates.
- `Cargo.lock` is committed; `cargo deny` runs in `cargo xtask check` and enforces the permissive license allowlist (MIT, Apache-2.0, BSD, ISC, MPL-2.0), advisory checks (yanked denied), wildcard/multiple-version bans and registry pinning. Workspace AGPL crates are listed explicitly; one narrow build-time exception exists for `unicode-ident` (Unicode-3.0 via `serde_derive`), recorded in ADR 0001 and [third-party-notices.md](../third-party-notices.md).
- The repository has no git dependencies and no unknown registries (`deny.toml` sources section).
- Packaging (`cargo xtask package`) uses only the standard library, the local Rust toolchain, the GNU `windres` resource compiler and Inno Setup 6 installed by the developer; generated artifacts go to the gitignored `dist/`. Packaging requires `windres` to embed the icon, manifest and version resource (it fails the build instead of shipping a resource-less executable), while a plain `cargo build` skips resource embedding with a warning when `windres` is unavailable.

## 4. Residual risks and open items

| Item | Status | Owner / milestone |
|---|---|---|
| DNS rebinding TOCTOU between webhook validation and connect | Accepted and documented (docs/alerts.md) | Alerts crate; revisit if a connect-time pinned resolver is added |
| App-side DPAPI-backed `SecretStore` implementation, alert/webhook settings UI and wiring (**not current behaviour**) | **Pending Phase B (issue #23 part 2)**; verify before the beta release | Phase B app integration, M8 security pass |
| Secret/webhook-URL redaction in app-level logs, error dialogs and crash logs | **Pending Phase B (issue #23 part 2)**; verify before the beta release | Phase B app integration, M8 security pass |
| Local crash log / optional minidump writer (local only, never uploaded) | **Pending Phase B (issue #23 part 2)**; define file names and retention, verify before the beta release | Phase B app integration, M8 security pass |
| System high-contrast theme mapping, UIA provider bridge, UIA exposure and keyboard walkthrough | Phase A (#44) provides the semantic shell, keyboard shortcut registry and headless/golden tests; the UIA provider bridge, keyboard chart crosshair, HC Light/system-mapping and the manual walkthrough are pending | Phase B / M8 accessibility pass |
| Windows 10 22H2 / Windows 11 clean-machine installer and uninstall checks | Manual checklist before the beta release | M8 release gate |
| Real-venue live smoke tests | Opt-in, outside the gate; never commit responses | M4/M9 |

## 5. Verification map

| Gate or suite | Covers |
|---|---|
| `cargo xtask check` | rustfmt, clippy `-D warnings`, all workspace tests (including storage crash/corruption tests, net mock-server tests, alerts SSRF/redaction tests, example SDK tests), crate boundary check (crate metadata + source scan for unsafe and platform tokens), `cargo deny`, gitleaks |
| `cargo xtask package` | Release build with embedded manifest/icon/version resource (requires `windres`), portable zip and installer from the frozen tree, SHA-256 sums, packaged-executable GPU smoke run (`ochart.exe --smoke --frames 20`, marker `OCHART_SMOKE_OK`; implemented by the Phase A app shell #44, needs a Direct3D 11 device) |
| Manual M8 security pass | Confirm the Phase A app shell performs no network access during demo/import flows (for example with Resource Monitor or a local proxy); **after Phase B lands:** confirm the app-side DPAPI-backed `SecretStore` and settings UI, confirm no secrets/webhook URLs in logs, error dialogs and crash logs, inspect a real crash log, verify no network traffic beyond enabled adapters/webhooks, run the accessibility/UIA checklist |

## 6. Reporting a vulnerability

See [SECURITY.md](../../SECURITY.md). Report privately through GitHub security advisories; do not open public issues for vulnerabilities and do not include real secrets or personal data.
