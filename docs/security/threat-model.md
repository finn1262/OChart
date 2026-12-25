# OChart threat model

> **Status:** final M8 security and privacy truth pass (issue #27), 2026-12-26, on the merged M0-M8 tree (Phase A shell #44, Phase B app integration #49/#50, UI Automation bridge #47/#48 and app wiring #50). This document describes the trust boundaries and security controls in OChart `0.1.0-beta.1`. Labels used below:
>
> - **In tree** - the control exists in the merged code and, where stated, is covered by the named automated tests/gates.
> - **Not yet run** - a manual release check or M9 beta activity that is still open and must be recorded before public beta/v1.0; it is not claimed as done here.
>
> Nothing in this repository has been tagged or released yet. The automated gates (`cargo xtask check`, `cargo xtask verify`) are green on the merged tree as recorded in [docs/testing.md](../testing.md); the manual and beta checks below are still open.

OChart is a local-first native Windows desktop application. It has **no server, no accounts, no listening sockets, no telemetry and no automatic uploads**. This removes whole classes of threats (account takeover, server-side multi-tenancy, hosted data redistribution) and concentrates the remaining risk in untrusted input files, untrusted network data, outbound webhook requests, and local secret/log handling.

## 1. Assets

| Asset | Why it matters | Where it lives |
|---|---|---|
| Workspace data | Watchlists, layouts, studies, drawings, alert rule mirror, imported dataset metadata. Losing or corrupting it breaks user trust. | `%LOCALAPPDATA%\OChart\workspace` (`workspace.json`, `.bak`, `journal.jsonl`, `app-prefs.conf`), `.ochb` dataset files under `datasets\` |
| Alert state and delivery log | Rule definitions, baselines, dedupe keys and redacted delivery attempts; needed for restart-safe alerting without re-delivery. | `%LOCALAPPDATA%\OChart\workspace\alert-state.json` (full rule definitions incl. webhook URL and opaque secret id; never secret values) |
| Webhook secrets | Possession lets someone sign requests that look like they came from the user's OChart. | Per-user Windows DPAPI blobs under `%LOCALAPPDATA%\OChart\secrets\<id>.bin` written by the app's `DpapiSecretStore`. Never in the workspace document, `alert-state.json`, exports, logs or UI semantics. |
| Local host and LAN | A webhook feature that can be pointed at arbitrary URLs could be abused for SSRF against the user's machine or network. | Outbound HTTP from `ochart-net`, gated by `ochart-alerts` SSRF validation and refreshed before every delivery attempt |
| Local crash/error logs | Panic messages and non-fatal errors can contain paths or accidental fragments of user input. | `%LOCALAPPDATA%\OChart\logs\crash-YYYYMMDD-HHMMSS-mmm.log` and `logs\errors.log`; local only, never uploaded |
| Integrity of the binary and its data | A malicious payload must not achieve code execution or crash the app. | `ochart.exe`, parsers, installer/portable zip, update-free distribution |
| Privacy of user activity | Charts watched, alerts configured, webhook URLs, crash logs. | Local files only; no telemetry |

## 2. Trust boundaries and attacker model

| Boundary | Untrusted input | Attacker capability |
|---|---|---|
| B1 File import | CSV/JSON OHLCV files, imported workspace JSON, external `.ochb` files, saved workspace/alert-state files | Can craft arbitrary bytes, huge files, pathological rows, reserved device names, workspace bombs |
| B2 Persistent state | `workspace.json`, `workspace.json.bak`, `journal.jsonl`, `alert-state.json`, datasets, `app-prefs.conf`, saved studies/drawings | Can be corrupted by a crash, disk fault, or edited by another local process/user |
| B3 Network ingest | HTTP responses and WebSocket frames from keyless public venues | A malicious or compromised endpoint, MITM without valid TLS, malformed/huge/fragmented frames |
| B4 Webhook egress | User-configured webhook URLs, DNS answers, remote responses | A user tricked into adding a URL, a malicious DNS resolver (rebinding), a hostile webhook receiver |
| B5 Local secrets and logs | Env vars, DPAPI blobs, alert delivery logs, crash/error logs | Another local user/process reading unprotected files; accidental secret echo into logs or bug reports |
| B6 Supply chain | Third-party crates, build tools | A malicious or vulnerable dependency, license contamination |

Out of scope: an attacker with administrator rights or physical access to the unlocked machine, OS/GPU driver vulnerabilities, and users deliberately compiling untrusted Rust code into their own build (v1 extensions are source compiled into the binary, not loaded at runtime).

## 3. Controls by boundary

### B1 Untrusted files (in tree: `ochart-data`, `ochart-storage`, `apps/ochart`)

- **CSV/JSON import (`ochart-data`, see [docs/data-format.md](../data-format.md)):** streaming row parser with explicit limits: `MAX_IMPORT_BYTES = 512 MiB`, `MAX_LINE_BYTES = 1 MiB`, `DEFAULT_MAX_IMPORT_ROWS = 1_000_000` (configurable, exceeding returns `TooManyRows`). Every value is validated before it becomes a `ClosedBar` (finite OHLCV, consistent high/low ranges, non-negative volume); bad rows are skipped with line number and reason and reported in `ImportReport`. A malformed structure, missing columns, duplicate mapping or non-UTF-8 input returns an explicit `ImportError`; nothing is indexed unchecked and nothing panics. Imports poll a cancellation flag before every row and return no partial result when cancelled. Dataset names are restricted to safe file stems, reject reserved Windows device names (including `CON.x` style) and are written atomically (temp file + rename). The Import dialog preview uses the same parser and caps recorded skips.
- **`.ochb` files (`ochart-data`):** fixed header/segment/footer checks, CRC-32 over header/payload/footer, segment row caps, file-size cap, per-row bar validation and strictly ascending times; truncation at any byte offset is rejected. Datasets are treated as untrusted when loaded into a pane.
- **Workspace document validation (`ochart-storage`, see [docs/storage.md](../storage.md)):** the document size is capped at 16 MiB compact JSON; identifiers, names, symbols, timezones, paths and free text are validated against strict character/length rules; collection caps bound every array (for example 64 layouts, 20,000 drawings, 1,000 alerts); dataset paths must be relative, `/`-separated, with no `..`, backslash, colon or drive. Validation collects at most 64 issues with JSON paths and truncates untrusted strings in messages.
- **Workspace import/export (`ochart-storage` + app dialog):** import enforces `MAX_IMPORT_FILE_BYTES = 32 MiB` (file length checked before reading), migrates, validates and requires the compact document to fit 16 MiB; `Replace` and `Merge` both validate the resulting document and require an explicit confirmation modal in the app. Exports are plain schema-version documents without envelopes or webhook secrets. Invalid imported studies/drawings/datasets are skipped with a visible recovery notice rather than crashing.
- **Alert state (`apps/ochart`, `ochart-alerts`):** `alert-state.json` is capped at 8 MiB; an oversized or corrupt file is preserved as `alert-state.json.corrupt` and alerts start empty with a visible recovery warning. Rule/series/condition/kind/series validation and state sanitization live in `ochart-alerts`; persisted delivery details are bounded and redacted.

### B2 Persistent state, snapshots, journal and recovery (in tree: `ochart-storage`, `apps/ochart`)

- **Newer files are never modified:** `WorkspaceStore::open` aborts before quarantining or cleanup when it sees an unsupported schema/format version in a snapshot, backup or journal record.
- **Recovery is non-destructive:** corrupt snapshots/backups are renamed to `workspace.corrupt.<n>.json` and never deleted; corrupt journal records are discarded, counted, summarised in one bounded warning and the pre-repair journal is copied to a quarantine slot first. Cleanup removes only leftover `*.tmp` files. Warnings are bounded (64 x 512 bytes); untrusted details are cut to a 160-byte preview.
- **Background persistence:** the `ochart-persist` worker writes workspace saves/snapshots, `alert-state.json` and atomic `app-prefs.conf` (temp file, `sync_all`, rename); the UI thread only enqueues requests and drains acknowledgements. Autosave debounces at 250 ms, snapshots every 30 s while editing, on `Ctrl+S` and on exit.
- **Verification:** crash-injection tests at every save/recovery point, truncated/corrupt/oversized/out-of-order journal records, corrupt snapshot fallback to `.bak`, quarantine tests, migration tests (v0 draft -> v1), export/import round trips, Phase B persistence tests, and corrupt/oversized alert-state quarantine tests in `alerts_flows`.

### B3 Malformed network frames and outbound HTTP/WebSocket (in tree: `ochart-net`, `ochart-adapters`, `apps/ochart`)

- **Runtime status (in tree):** the app stays offline in the demo workspace, CSV/JSON import, replay setup and `ochart --smoke`. It opens outbound connections **only** when the user selects one of the seven wave-1 keyless venues (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit) for a pane, or saves an alert rule with a webhook URL (delivery only when that rule triggers). History fetches and WebSocket streams run on per-pane worker threads (`ochart-live-hist-<pane>`, `ochart-live-ws-<pane>`); changing source cancels them via cooperative tokens and discards late messages. Reconnect backoff is bounded (5 attempts), `OFFLINE` panes require explicit Retry/re-selection, and reconnects refetch history so gaps heal without duplicates. Malformed venue messages are ignored, counted and recorded as a pane feed error without breaking the stream.
- **TLS:** all HTTPS/WSS connections verify the server certificate and host name through Windows SChannel (the approved TLS foundation); certificate verification is always on and cannot be disabled by configuration. There is no plaintext fallback for `https`/`wss` URLs.
- **Own protocol clients:** HTTP/1.1 and RFC 6455 WebSocket are implemented in `ochart-net` (see [docs/adapters.md](../adapters.md)). Handshakes are validated (status 101 plus `Sec-WebSocket-Accept` computed from the key with our own SHA-1 + base64); client frames are masked; fragmented messages are reassembled; ping/close handling is explicit. Frame payloads are bounded (default 4 MiB, configurable; adapters use 1 MiB live-message cap), history bodies are capped (4 MiB for adapters), redirects are bounded by `max_redirects` (zero for webhooks), requests have timeouts, and cancellation is cooperative. Header and URL parsing reject malformed authorities, invalid ports, whitespace, control characters and backslashes.
- **Venue adapters (`ochart-adapters`):** treat every payload as untrusted; parse defensively with explicit errors, never panic; enforce documented depth/bar caps and self-imposed client rate limits with one failing venue isolated from the others. Tests use only synthetic provider-shaped payloads and local mock HTTP/WebSocket servers (ADR 0004). Live smoke tests are opt-in, outside the gate, and their output is never committed; a recorded opt-in smoke run passed for all seven venues (see [docs/adapters.md](../adapters.md) section 7).
- **No listening sockets:** OChart never opens a TCP/UDP listener. All network activity is outbound client connections to enabled venue adapters and user-configured webhooks.
- **Verification:** `ochart-net` unit tests over local `TcpListener` mock servers (chunked/content-length/redirect/oversize/timeout/cancel; WS handshake/frame/fragment/ping/close/oversize), adapter unit/mock-HTTP/mock-WS tests, app `live_feed_flows.rs` (10 tests against local mock HTTP + WebSocket servers: history + forming/closed replacement, reconnect healing without duplicates, malformed messages, cancel on source change, per-pane isolation, stale/delayed via injected clock, reconnect exhaustion -> OFFLINE -> Retry -> healed LIVE without duplicates), and opt-in live smoke tests. **Not yet run:** the manual 1-hour real-endpoint soak per venue (M8/M9 release check; tracked in `docs/testing.md`).

### B4 Webhook SSRF and delivery (in tree: `ochart-alerts`, `apps/ochart`; see [docs/alerts.md](../alerts.md))

| Control | Behaviour |
|---|---|
| Scheme | Only `http` and `https` (case-insensitive); `ws`, `wss`, `ftp`, `file` and schemes without `://` are rejected. |
| Userinfo | Rejected outright, including `https://public.example@127.0.0.1/` tricks; userinfo is never stored or sent. |
| Syntax | Parsed with `ochart_net::Url::parse`; URLs over 2048 bytes, whitespace/control characters and malformed hosts are rejected. |
| Address check | Immediately before **every** attempt: IP literals are classified directly and host names are resolved (`ToSocketAddrs`) — every resolved address must be public unicast. Blocked: unspecified, loopback, private, CGNAT/shared, link-local, documentation, unique-local, multicast, broadcast and reserved ranges, for IPv4, IPv6 and IPv4-mapped/compatible/NAT64 forms. |
| Local endpoints | `allow_local` defaults to `false`; the explicit Settings switch "Allow local/private webhook endpoints" is required for `127.0.0.1`/LAN receivers, is persisted in `app-prefs.conf`, and is rechecked before every delivery attempt; scheme/userinfo/syntax checks still apply. |
| Redirects | Refused (`max_redirects = 0`); a 3xx with `Location` is recorded as blocked and not followed. |
| Timeouts & retries | 10 s per attempt, at most 3 attempts, exponential backoff (base 500 ms) capped at 8 s, response body cap 64 KiB (never logged), exactly one HTTP request per logged attempt (fresh client per attempt so a hidden pool retry cannot duplicate a POST). Retries only for transport failures and 5xx. |
| Signing | `X-OChart-Timestamp` (attempt start, UTC ms) + `X-OChart-Signature: sha256=<hex HMAC-SHA-256(secret, timestamp_ascii || body_bytes)>`; payloads never contain the URL, secret, response data or account data. |
| Error text | Error messages never echo the URL path or query string. |

The app wires this into the Alerts dialog (rule editor validates the URL before save; masked secret field), a background delivery worker (`ochart-alert-webhook`) that resolves the secret through `DpapiSecretStore` and calls `WebhookSender::deliver`, and redacted History rows. `apps/ochart/tests/alerts_flows.rs` exercises a local `TcpListener` receiver with HMAC verification, exactly one signed delivery per eligible bar, bounded retries, SSRF opt-in blocking, restart dedupe and no re-delivery, and DPAPI secret absence from workspace/logs/UI.

**Residual risk (documented, accepted):** DNS rebinding TOCTOU. Validation resolves the host immediately before each attempt, but `ochart-net` resolves it again when opening the TCP connection; a malicious resolver could answer public during validation and private at connect time. Redirects are refused, TLS binds to the host name, every retry re-validates, and local endpoints are blocked by default. The remaining window is accepted and tracked in docs/alerts.md.

### B5 Local secrets, redaction, logs and crash data

- **No bundled secrets (in tree):** no API keys, accounts or tokens ship with the binary. Wave-1 venues are keyless public feeds (ADR 0004). Future BYOK keys come from environment variables or user configuration only.
- **Webhook secrets (in tree):** alert rules and `alert-state.json` persist only an opaque `webhook_secret_id`; secret values never enter the workspace document, `AlertState`, events, log entries or error messages. The app's `DpapiSecretStore` (`apps/ochart/src/alerts_ui.rs`) validates ids to safe file names, protects secrets with current-user DPAPI (`CryptProtectData` via `ochart-platform-windows::protect_secret`, `CRYPTPROTECT_UI_FORBIDDEN`, no prompts, empty input rejected), writes atomically (temp file, `sync_all`, rename) to `%LOCALAPPDATA%\OChart\secrets\<id>.bin` and decrypts on demand on the delivery worker without caching. The rule editor's masked field updates an internal draft only; the draft is never placed in the text field, display list, semantics/UIA `Value` or `Debug` (prints `<redacted>`), and is cleared on close. Removing a rule prunes its DPAPI blob when unused. Deleting the blob makes webhook delivery report a blocked/missing secret; copying a workspace to another Windows user does not reveal secrets (the user re-enters the secret). `MemorySecretStore` remains test/headless only.
- **Redaction in alert delivery (in tree, `ochart-alerts`):** delivery details stored in the alert log have every occurrence of the secret replaced with `[redacted]`, control characters removed and text truncated to 240 bytes on a UTF-8 boundary. Response bodies are never read into the log. `AlertEvent`'s `Debug` prints `<configured>` instead of the webhook URL, and alert error/delivery-log strings never include the URL path or query string.
- **Caveat:** the webhook URL itself is user configuration stored on the rule (and in `alert-state.json` and the workspace alert mirror), so query-string tokens in a URL would be persisted and shown in rule settings; prefer the signing secret and avoid tokens in URLs. Webhook secrets and alert runtime state are not transferred by Export workspace/import.
- **Local crash/error logs (in tree, `apps/ochart/src/crashlog.rs`):** the desktop binary installs a panic hook writing sanitized text logs **only** under `%LOCALAPPDATA%\OChart\logs\`: `crash-YYYYMMDD-HHMMSS-mmm.log` (UTC timestamp, app version, thread name, panic location, sanitized message; up to 2,000 message bytes / 400 location bytes before redaction) and `logs\errors.log` for non-fatal sanitized errors (for example GUI startup or UIA attach failure; `record_error_default`). Redaction replaces values after credential keywords (`secret`, `token`, `password`, `passwd`, `api_key`/`apikey`, `authorization`, `webhook`) in unquoted, quoted, spaced and JSON key/value forms with `[redacted]`, removes control characters and replaces absolute Windows paths (drive-letter or UNC roots) with `[path]`. Environment variables, command-line arguments, file contents, market data and credentials are never collected. Logs are **never uploaded automatically** and never sent anywhere unless the user explicitly attaches them to a report; there is no retention limit/rotation (files remain until the user deletes them). **No optional minidump writer exists in this build** (text logs only). Covered by `apps/ochart/tests/crashlog.rs` (4 tests); a manual inspection of a real crash log for secrets/URLs is **not yet run** and stays on the pre-release checklist.
- **Diagnostics:** About > **Copy diagnostics** copies version, renderer, theme, timezone, DPI, viewport, layout, active pane, study summary, swarm on/off and schema version only — no secrets, paths or market data.
- **Repository hygiene (in tree):** `.gitignore` excludes `.env*`, `*.pem`, `*.key`, `*.p12`, `secrets/`; `.env.example` keeps empty placeholders; gitleaks runs in `cargo xtask check` with `.gitleaks.toml`; issues/PRs are public and must never contain secrets or private data.

**Local logs, privacy and no telemetry:**

- **Policy (binding for the beta and v1):** OChart has **no telemetry, analytics, trackers, ads or automatic uploads**. The only outbound traffic is enabled data adapters and user-configured webhooks. Crash logs and optional minidumps are written **only** to a local folder under the per-user app data directory; they are **never uploaded automatically**. Local logs must not contain secrets, webhook secrets, full webhook URLs with query strings, or imported market data beyond bounded diagnostics. The user can inspect and delete them at any time. No listening sockets, no local web server, no auto-update service and no cloud sync in v1.
- **Current state:** app data lives under `%LOCALAPPDATA%\OChart` (`workspace/`, `datasets/`, `secrets/`, `logs/`). The panic hook, sanitized crash/error log writer and redaction described above are implemented; minidumps are not implemented. Retention is manual (no automatic deletion). A manual crash-log inspection before release remains open.

### B6 Supply chain and dependencies (in tree)

- Runtime dependencies are limited to the D8 foundation allowlist (`windows` 0.101.0, `serde`/`serde_json`, TLS via SChannel, own SHA-256/HMAC in `ochart-storage`). No charting, UI, windowing, async-runtime, webview or scripting crates. The Phase B app integration added **no external crate**; `Cargo.lock` only gained internal workspace edges for `apps/ochart` (`ochart-alerts`, `ochart-indicators`, `ochart-net`, `ochart-replay`), so [third-party-notices.md](../third-party-notices.md) is unchanged.
- `Cargo.lock` is committed; `cargo deny` runs in `cargo xtask check` and enforces the permissive license allowlist (MIT, Apache-2.0, BSD, ISC, MPL-2.0), advisory checks (yanked denied), wildcard/multiple-version bans and registry pinning. Workspace AGPL crates are listed explicitly; one narrow build-time exception exists for `unicode-ident` (Unicode-3.0 via `serde_derive`), recorded in ADR 0001 and [third-party-notices.md](../third-party-notices.md).
- The repository has no git dependencies and no unknown registries (`deny.toml` sources section).
- Packaging (`cargo xtask package`) uses only the standard library, the local Rust toolchain, the GNU `windres` resource compiler and Inno Setup 6 installed by the developer; generated artifacts go to the gitignored `dist/`. Packaging requires `windres` to embed the icon, manifest and version resource (it fails the build instead of shipping a resource-less executable), while a plain `cargo build` skips resource embedding with a warning when `windres` is unavailable.

## 4. Residual risks and open items

| Item | Status | Owner / milestone |
|---|---|---|
| DNS rebinding TOCTOU between webhook validation and connect | Accepted and documented (docs/alerts.md) | Alerts crate; revisit if a connect-time pinned resolver is added |
| Webhook delivery at-most-once across crashes | Accepted and documented; bounded in-process retries only, no persisted retry queue | Alerts app wiring; post-beta if needed |
| Lexical crash-log redaction | In tree (keyword list + quoted/JSON forms + absolute path redaction); messages without a credential keyword can still contain a bare URL or non-Windows-path text. Manual real-log inspection before beta | App / M8 checklist (not yet run) |
| Workspace persistence permissions | Normal per-user Windows file permissions under `%LOCALAPPDATA%\OChart`; no extra encryption for workspace/alert state (only webhook secrets use DPAPI) | Storage; documented |
| Manual security/log inspection and clean-VM installer/uninstall check | **Not yet run**; local silent installer test on the reference machine is recorded in docs/testing.md | M8/M9 release gates |
| Manual accessibility/UIA pass (Narrator / Accessibility Insights), keyboard chart crosshair, HC Light/system high-contrast mapping, UIA live-region events and range/expand/scroll patterns | Headless UIA wiring and goldens are in tree; the manual pass and remaining accessibility items are open follow-ups | M8/M9 accessibility pass |
| 1-hour real-endpoint live soak per wave-1 venue | **Not yet run** (automated tests use local mock servers; opt-in smoke run passed per docs/adapters.md) | M8/M9 release gate |
| Public beta evidence (>= 2 weeks, >= 5 external reports) | **Not yet run** | M9 |
| Real-venue live smoke tests in the regular gate | Intentionally excluded (opt-in, outside gate; never commit responses) | M4/M9 policy |

## 5. Verification map

| Gate or suite | Covers |
|---|---|
| `cargo xtask check` | rustfmt, clippy `-D warnings`, all workspace tests (including storage crash/corruption tests, alert-state/SSRF/redaction tests, net mock-server tests, app `alerts_flows`/CRUD/DPAPI secret tests, `crashlog` tests, `uia_flows`, live-feed mock-server flows, example SDK tests), crate boundary check (crate metadata + source scan for `unsafe` and platform tokens), `cargo deny`, gitleaks |
| `cargo xtask test-ui` | Headless renderer/UI/engine/app suites on the CPU rasterizer; with `OCHART_GPU_TESTS=1` adds the opt-in Direct3D 11 GPU smoke test |
| `cargo xtask package` | Release build with embedded manifest/icon/version resource (requires `windres`), portable zip <= 30 MiB, Inno Setup per-user installer, `SHA256SUMS.txt`, and the packaged-executable GPU smoke run (`ochart.exe --smoke --frames 20`, marker `OCHART_SMOKE_OK`) |
| Local final M8 verification | `cargo xtask verify`, `cargo xtask bench`, GPU test-ui and a local silent installer install/uninstall test are recorded in [docs/testing.md](../testing.md) (reference machine, not a clean VM) |
| Manual M8 security/UX pass (not yet run) | Inspect a real crash/error log for secrets and paths; verify no network traffic during demo/import/replay flows and only enabled adapters/webhooks during live use; verify DPAPI blob handling and workspace permissions on a clean Windows 10/11 VM; run the manual Narrator/Accessibility Insights and keyboard-only walkthrough; run the 1-hour per-venue live soak |

## 6. Reporting a vulnerability

See [SECURITY.md](../../SECURITY.md). Report privately through GitHub security advisories; do not open public issues for vulnerabilities and do not include real secrets or personal data.
