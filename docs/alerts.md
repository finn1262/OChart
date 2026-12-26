# Alerts (`ochart-alerts`)

Status: implemented (issue #24, milestone M6). This document describes the alert rule model, the
bar-close-only evaluation state machine, persisted dedupe state, the audit/delivery log, SSRF-safe
webhook URL validation, HMAC-SHA-256 webhook signing and the delivery/retry policy implemented in
`crates/ochart-alerts`.

The crate uses only the standard library, `serde`/`serde_json` (state persistence), and the
workspace crates `ochart-core` (bars, series keys, timeframes), `ochart-net` (HTTP/1.1 client) and
`ochart-storage` (SHA-256, HMAC-SHA-256, constant-time comparison). It has no unsafe code, no UI,
no filesystem I/O, no secret storage and no implicit threads: the application schedules evaluation
and webhook delivery on its own worker threads.

## Module map

| Module | Contents |
|---|---|
| `rule` | `AlertRule`, `AlertSeriesKey`, `AlertDirection`, `AlertCondition`, `AlertMode`, `MissedPolicy`, `crossing_condition`, `is_valid_rule_id` |
| `engine` | `AlertEngine`: rule management, `evaluate_closed`, persisted statuses/dedupe/log, JSON save/load, `record_delivery` |
| `state` | `AlertState`, `RuleStatus`, `DedupeKey`, `AlertLogEntry`, `AlertLogKind`, `AlertEvent`, `DeliveryAttempt`, `DeliveryOutcome`, limits |
| `signing` | `webhook_signature`, `webhook_mac`, `verify_webhook_signature`, `verify_webhook_signature_at`, `WebhookPayload` |
| `ssrf` | `validate_webhook_url`, `blocked_ip_range`, `MAX_WEBHOOK_URL_LEN` |
| `webhook` | `WebhookSender`, `WebhookConfig`, timeout/attempt/backoff/response limits |
| `secret` | `SecretStore` trait and `MemorySecretStore` (tests/headless) |
| `clock` | `AlertClock` wall-clock trait and `SystemAlertClock` |
| `error` | `AlertError`, `WebhookUrlError`, `BlockedRange`, `SignatureError` |
| `redact` (private) | Secret replacement, control-character stripping and UTF-8-safe truncation |

## Rules

`AlertRule` is a plain serde type (no secrets):

| Field | Type | Meaning |
|---|---|---|
| `id` | `String` | Unique rule id: 1-64 bytes, first ASCII alphanumeric, then ASCII alphanumeric or `- _ . :` (same rules as workspace identifiers) |
| `series` | `AlertSeriesKey` | `{ venue, symbol, timeframe }` strings; converts to/from `ochart_core::SeriesKey` (`from_series_key`, `to_series_key`, `timeframe_duration_ms`) |
| `level` | `f64` | Trigger price; must be finite |
| `direction` | `AlertDirection` | `above`, `below` or `both` |
| `mode` | `AlertMode` | `once` or `every_crossing` |
| `enabled` | `bool` | Disabled rules never trigger |
| `sound` | `bool` | Copied to `AlertEvent::sound`; the app plays the sound |
| `webhook_url` | `Option<String>` | Optional http/https endpoint (1-2048 bytes, no whitespace/control characters) |
| `webhook_secret_id` | `Option<String>` | Opaque id resolved through `SecretStore` at delivery time; required iff `webhook_url` is set |
| `missed_policy` | `MissedPolicy` | `ignore_missed` (default) or `evaluate_missed` |
| `created_ms` | `i64` | UTC epoch milliseconds the rule was created |

`AlertRule::new(id, series, level, direction)` validates and returns an enabled, repeating rule
with sound on, no webhook and `ignore_missed`. Builder methods (`with_mode`, `with_enabled`,
`with_sound`, `with_missed_policy`, `with_created_ms`, `with_webhook`, `without_webhook`) do
not validate; `validate()` and `AlertEngine::add_rule` do.

Webhook endpoints and secrets are deliberately outside the storage workspace schema: the workspace
`AlertRecord` holds only rule definitions, while alerts' own state JSON holds the full `AlertRule`
(including the endpoint URL) and runtime state. Secret values are never persisted by this crate.

## Evaluation state machine (bar close only)

`AlertEngine::evaluate_closed(&mut self, series: &SeriesKey, bar: &ClosedBar, now_ms: i64) ->
Vec<AlertEvent>`

- **Type-level bar-close guard.** The engine only accepts a validated `ClosedBar`; there is no API
  that accepts a `FormingBar`, so a provisional bar can never trigger an alert.
- **No lookahead.** An evaluation reads only the supplied closed bar and the persisted per-rule
  baseline (previous close and bar open time). Running the same rules on the same closed-bar
  sequence always produces identical events, log entries and state.
- **Rule order.** Rules are evaluated in the order they were added; events and log entries are
  appended in that deterministic order.
- **Bootstrap.** The first closed bar evaluated for a rule (after it is added, or after a state
  load without a baseline) sets `last_bar_time`/`last_close` and never triggers. A crossing
  requires a previous close, so adding or re-enabling a rule mid-series cannot fire on stale
  history.
- **Cross definitions** (`crossing_condition`, strict inequalities):
  - cross above: `previous_close <= level && close > level` → `AlertCondition::CrossAbove`
  - cross below: `previous_close >= level && close < level` → `AlertCondition::CrossBelow`
  - A bar that closes exactly at the level (or a wick that merely touches it) is **not** a cross:
    neither strict inequality holds. Starting exactly at the level and then closing beyond it is a
    cross, because the first condition uses `<=`/`>=`.
  - The direction filters the crossing: `Above` only accepts `CrossAbove`, `Below` only
    `CrossBelow`, `Both` accepts either. A bar can only produce one condition.
- **Duplicates and stale bars.** If the bar's open time is less than or equal to the rule's
  `last_bar_time`, it is never evaluated for triggering:
  - if a dedupe key exists for a condition of this rule and that bar time, a
    `SuppressedDuplicate` log entry is appended (one per matching condition);
  - otherwise the bar is ignored silently.
  This makes duplicate closed-bar delivery, out-of-order history and re-evaluation after restart
  idempotent. The baseline is not moved backwards.
- **Gaps / missed bars.** A gap is detected when the new bar's open time is **more than one
  timeframe interval** after `last_bar_time` (`bar_time > last_bar_time + timeframe.duration_ms()`).
  - `IgnoreMissed` (default): skip evaluation of this bar, advance the baseline to its close and
    append an `AlertLogKind::MissedOffline` entry (`condition = None`, no delivery). This avoids
    firing alerts for crossings that may have happened while the application was offline.
    Duplicate delivery of the gap bar adds nothing.
  - `EvaluateMissed`: treat the last known close as the previous close and the new bar's close as
    the current close, run the normal cross test and trigger if it crosses. Missed bars are never
    synthesized or replayed and no `MissedOffline` entry is recorded for an evaluated gap.
  - A bar exactly one interval later is contiguous and always evaluated normally.
- **Disabled rules.** Disabled rules never emit events or write dedupe keys. Their baseline stays
  warm (it advances every bar, including across gaps under `IgnoreMissed` which logs
  `MissedOffline`), and a crossing observed while disabled appends an `AlertLogKind::Disabled`
  entry with the condition that would have fired. Re-enabling the rule therefore starts from the
  latest close without a synthetic bootstrap.
- **Once vs every crossing.**
  - `EveryCrossing`: every new crossing (a crossing whose dedupe key is not present) triggers and
    records its dedupe key.
  - `Once`: the first trigger sets the persisted `once_triggered` status flag; later crossings are
    suppressed silently (baseline still advances, no log entry, no dedupe key) until
    `rearm_rule(id)` is called explicitly. Re-arming clears `once_triggered`, keeps the baseline,
    dedupe keys and log history, and lets the next new crossing bar trigger again. Re-evaluating
    the bar that already triggered stays suppressed by its dedupe key.
- **Dedupe key.** `DedupeKey { bar_time, rule_id, condition }` is inserted atomically with a
  trigger. `AlertState` persists it, so a restarted engine cannot re-trigger or re-deliver for the
  same rule id, bar open time and condition. When more than `MAX_DEDUPE_KEYS` (4096) keys exist,
  the keys with the oldest bar open time are evicted first; stale-bar suppression and the
  `once_triggered` flag keep semantics correct regardless.
- **Trigger side effects.** On trigger the engine records a dedupe key, updates the rule status
  (`once_triggered` for `Once`, `last_triggered_ms`, saturating `trigger_count`) and appends an
  `AlertLogKind::Triggered` entry with an empty `delivery` list. It returns an `AlertEvent` with
  the rule id, series, bar open time, condition, close price, level, `now_ms` as
  `triggered_at_ms`, `sound`, `webhook_url` and `webhook_secret_id`. No network, disk, UI or
  secret lookup happens inside evaluation.

### Rule management

- `add_rule` validates, rejects duplicate ids and enforces `MAX_RULES` (1000).
- `update_rule` replaces the definition. Changing series, level or direction resets the baseline
  (the next closed bar bootstraps without triggering). Changing mode clears `once_triggered`;
  otherwise `once_triggered` stays set until `rearm_rule`. Dedupe keys and log history are kept.
- `set_enabled` toggles `enabled` while keeping the baseline.
- `remove_rule` drops the rule, its status and its dedupe keys; log history is kept.
- `clear_log` empties only the persisted log.
- `rearm_rule` clears the `Once` exhaustion flag and returns `UnknownRule` for missing ids.

## Persisted state

`AlertEngine::to_json()` / `to_json_pretty()` / `to_value()` serialize the complete
`AlertState`; `from_json` / `from_value` / `from_state` validate it before use. JSON is
deterministic for a given state (rules in order, `BTreeMap`/`BTreeSet` ordering).

```json
{
  "schema_version": 1,
  "rules": [ { "id": "btc-above-100", "series": { "venue": "DEMO", "symbol": "BTCUSD", "timeframe": "1m" },
               "level": 100.0, "direction": "above", "mode": "once", "enabled": true, "sound": true,
               "webhook_url": "https://example.invalid/hook", "webhook_secret_id": "primary",
               "missed_policy": "ignore_missed", "created_ms": 0 } ],
  "statuses": { "btc-above-100": { "once_triggered": true, "last_bar_time": 60000, "last_close": 101.0,
                                   "last_triggered_ms": 2000, "trigger_count": 1 } },
  "dedupe_keys": [ { "bar_time": 60000, "rule_id": "btc-above-100", "condition": "cross_above" } ],
  "log": [ { "timestamp_ms": 2000, "rule_id": "btc-above-100",
             "series": { "venue": "DEMO", "symbol": "BTCUSD", "timeframe": "1m" }, "bar_time": 60000,
             "condition": "cross_above", "price": 101.0, "level": 100.0, "kind": "triggered",
             "delivery": [ { "attempt": 1, "timestamp_ms": 1700000000000,
                             "outcome": { "Success": { "status": 200 } } } ] } ]
}
```

Load rules:

- `schema_version` must be present and equal `ALERT_STATE_SCHEMA_VERSION` (1); another version
  returns `AlertError::UnsupportedSchemaVersion`, malformed JSON returns `InvalidJson`, and
  missing/invalid structural fields return `InvalidState`/`InvalidJson`.
- Harmless stale references are sanitized on load: statuses and dedupe keys for rule ids that no
  longer exist are dropped, a default status is added for rules lacking one, and an incomplete
  baseline (`last_bar_time`/`last_close` not both present) is reset to no baseline.
- Every rule, status, dedupe key and log entry is validated: finite prices/levels, valid
  series/rule ids, condition/kind consistency, delivery detail length and control-character
  rules, schema version and hard caps. Violations return `AlertError::InvalidState` so the
  application can quarantine the file with a visible warning.
- Deployment rollback note: the engine trusts a loaded `statuses` map. Normal saves always
  include it.

### Log entry kinds

| `kind` | `condition` | When | `delivery` |
|---|---|---|---|
| `triggered` | `Some` | Rule crossed and triggered | Initially empty; filled by `record_delivery`/`apply_delivery` |
| `suppressed_duplicate` | `Some` | Same rule, bar time and condition was already processed | Empty |
| `disabled` | `Some` | Rule crossed while disabled | Empty |
| `missed_offline` | `None` | Gap skipped under `ignore_missed` | Empty |

The log keeps the newest `MAX_LOG_ENTRIES` (512) entries; oldest entries are evicted first.
`condition` is `Option<AlertCondition>` because gap skips are not tied to a specific crossing;
this is the only shape difference from a flat condition field in the issue text.

### Delivery recording

`evaluate_closed` performs no I/O. The application runs `WebhookSender::deliver` on an I/O
worker thread and records the returned attempts:

```rust
use ochart_alerts::{AlertEngine, AlertEvent, WebhookSender, CancelToken};
use ochart_alerts::{SecretStore, AlertClock};

fn deliver_event(
    engine: &mut AlertEngine,
    event: &AlertEvent,
    sender: &WebhookSender,
    secrets: &dyn SecretStore,
    clock: &dyn AlertClock,
    cancel: &CancelToken,
) {
    if event.webhook_url.is_none() {
        return;
    }
    let attempts = sender.deliver(event, secrets, clock, cancel); // blocking: I/O thread only
    engine.apply_delivery(event, attempts);
}
```

`record_delivery(rule_id, bar_time, condition, attempts)` updates the most recent matching
`Triggered` entry (returns `false` when none exists). Stored attempts are capped at
`MAX_RECORDED_DELIVERY_ATTEMPTS` (8) and detail strings are stripped of control characters and
truncated to `MAX_DELIVERY_DETAIL_LEN` (240) bytes.

## Webhook payload and signing

A webhook request is an HTTP/1.1 `POST` with `Content-Type: application/json` and two headers:

| Header | Value |
|---|---|
| `X-OChart-Timestamp` | Attempt start time: UTC Unix epoch milliseconds as a decimal ASCII string |
| `X-OChart-Signature` | `sha256=` + lowercase hex HMAC-SHA-256 |

The signed message is the timestamp header ASCII bytes followed **directly** by the raw body bytes
(no separator, no newline):

```text
message   = timestamp_ascii_bytes || body_bytes
signature = "sha256=" || lowercase_hex(HMAC-SHA-256(key = webhook_secret, message))
```

SHA-256 and HMAC-SHA-256 come from `ochart_storage::crypto` (pure Rust, FIPS 180-4 / RFC 2104 /
RFC 4231 test vectors in `crates/ochart-storage/src/crypto.rs`). The timestamp bytes are the
ASCII decimal representation produced by `timestamp_ms.to_string()`.

The JSON body (`WebhookPayload`, schema version 1) is encoded once per delivery with
`serde_json` and those exact bytes are signed and sent:

```json
{
  "schema_version": 1,
  "event": "alert_triggered",
  "rule_id": "btc-above-100",
  "series": { "venue": "DEMO", "symbol": "BTCUSD", "timeframe": "1m" },
  "condition": "cross_above",
  "price": 101.0,
  "level": 100.0,
  "bar_time": 60000,
  "triggered_at_ms": 2000,
  "message": "DEMO BTCUSD (1m) alert: close 101 crossed above 100"
}
```

Payloads never contain the webhook URL, the secret, response data or account information.
`condition` is `cross_above` or `cross_below`.

### Receiver verification snippet

Verify against the **raw body bytes before parsing JSON**, reject stale timestamps and compare in
constant time. Using the helpers in this crate:

```rust
use ochart_alerts::{verify_webhook_signature_at, SignatureError, WEBHOOK_TIMESTAMP_TOLERANCE_MS};

fn verify_webhook_request(
    secret: &str,
    timestamp_header: &str,
    signature_header: &str,
    raw_body: &[u8],
    now_ms: i64,
) -> Result<(), SignatureError> {
    // 1. Check timestamp format/freshness and the HMAC over timestamp bytes + raw body bytes.
    verify_webhook_signature_at(
        secret,
        timestamp_header,
        signature_header,
        raw_body,
        now_ms,
        WEBHOOK_TIMESTAMP_TOLERANCE_MS, // 5 minutes
    )?;
    // 2. Only now parse raw_body as JSON and act on the alert.
    Ok(())
}
```

Independent verification (Python standard library only, same arithmetic):

```python
import hashlib, hmac, json

def verify(secret: str, timestamp: str, signature: str, raw_body: bytes, now_ms: int) -> bool:
    if not signature.startswith("sha256="):
        return False
    ts = int(timestamp)                       # reject ValueError
    if abs(now_ms - ts) > 5 * 60 * 1000:      # 5 minute freshness window
        return False
    message = timestamp.encode("ascii") + raw_body
    expected = hmac.new(secret.encode("utf-8"), message, hashlib.sha256).hexdigest()
    if not hmac.compare_digest("sha256=" + expected, signature):
        return False
    payload = json.loads(raw_body)            # parse only after verification
    return payload.get("schema_version") == 1 and payload.get("event") == "alert_triggered"
```

Rules for receivers: use the timestamp header string exactly as received (do not re-format it
before hashing), hash the exact bytes of the request body, require the `sha256=` prefix and 64 hex
characters, and use a constant-time comparison (the crate accepts upper- or lower-case hex;
emitted signatures are lowercase). Replay protection beyond the freshness window is the
receiver's responsibility (for example dedupe on `rule_id` + `bar_time` + `condition`).

## SSRF-safe URL validation

`validate_webhook_url(url, allow_local)` runs immediately before **every** attempt inside
`WebhookSender::deliver` (and can be called directly):

1. Reject empty or longer-than-2048-byte URLs.
2. Only `http` and `https` schemes (case-insensitive) are accepted; `ws`, `wss`, `ftp`, `file`
   and everything else is rejected with `WebhookUrlError::UnsupportedScheme`. URLs without
   `://` are invalid.
3. Userinfo is rejected outright (`WebhookUrlError::UserInfo`), including tricks like
   `https://public.example@127.0.0.1/`; userinfo is never sent or stored.
4. Syntax is parsed with `ochart_net::Url::parse` (rejects malformed authorities, invalid ports,
   whitespace/control characters, backslashes and invalid hosts).
5. Unless `allow_local` is `true`: IP literals are classified directly and host names are
   resolved with `std::net::ToSocketAddrs` (**resolve-then-check**). Every returned address must
   be public unicast; if any resolved address falls in a blocked range the URL is rejected.

| Blocked range | IPv4 | IPv6 |
|---|---|---|
| unspecified | `0.0.0.0/8` | `::` |
| loopback | `127.0.0.0/8` | `::1`, IPv4-mapped/compatible loopback |
| private | `10/8`, `172.16/12`, `192.168/16` | IPv4-mapped private |
| shared / CGNAT | `100.64/10` | — |
| link-local | `169.254/16` | `fe80::/10` |
| documentation | `192.0.2/24`, `198.51.100/24`, `203.0.113/24` | `2001:db8::/32` |
| unique-local | — | `fc00::/7` |
| multicast | `224/4` | `ff00::/8` |
| broadcast | `255.255.255.255` | — |
| reserved | `192.0.0.0/24`, `192.88.99.0/24`, `198.18.0.0/15`, `240/4` | `100::/64`, `2001:2::/48`, `2001:10::/28`, `2001:20::/28`, `5f00::/16` |

IPv4-mapped (`::ffff:a.b.c.d`), IPv4-compatible (`::a.b.c.d`) and NAT64 (`64:ff9b::/96`)
IPv6 addresses are classified by their embedded IPv4 address.

`allow_local` maps to the application's explicit "allow local webhook endpoints" setting. It
defaults to `false` in `WebhookConfig::default()`. When `true`, the address-range check and DNS
resolution are skipped (so `http://127.0.0.1:...` receives local test servers and user LAN
hooks); scheme, userinfo and syntax checks still apply. Error messages never echo the URL path
or query string.

**Residual risk (DNS rebinding):** validation resolves the host immediately before each attempt,
but `ochart-net` resolves the host name again when it opens the TCP connection. A malicious
resolver could answer with a public address during validation and a private one at connect time
(TOCTOU). Redirects are refused (`max_redirects = 0`), TLS certificate verification binds the
connection to the host name, and every retry re-validates; the remaining rebinding window is
accepted and documented rather than silently ignored.

## Delivery, retries, timeouts and redirects

`WebhookSender::deliver(&self, event, secrets: &dyn SecretStore, clock: &dyn AlertClock,
cancel: &CancelToken) -> Vec<DeliveryAttempt>` performs blocking network I/O on the calling
worker thread. If `event.webhook_url` is `None`, it returns an empty vector. Otherwise at least
one attempt is returned.

Defaults (`WebhookConfig::default()`, `WebhookSender::new()`):

| Setting | Default | Allowed range |
|---|---|---|
| Per-attempt total timeout | 10 000 ms (`WEBHOOK_TIMEOUT_MS`) | 1..=60 000 ms |
| Attempts per delivery | 3 (`WEBHOOK_MAX_ATTEMPTS`) | 1..=3 |
| Backoff base | 500 ms (`WEBHOOK_BACKOFF_BASE_MS`) | any `u64`; delay capped at 8 000 ms |
| Redirects | 0 (never followed) | fixed |
| Response body cap | 64 KiB | 1 B..=1 MiB |
| Local endpoints | blocked (`allow_local = false`) | explicit opt-in |

Retry matrix:

| Result | Outcome recorded | Retry? |
|---|---|---|
| 2xx | `Success { status }` | No |
| 3xx without `Location` | `HttpStatus(status)` | No |
| 3xx with `Location` | `Blocked("redirect refused ...")` (`ochart-net` `RedirectLimit`, because `max_redirects = 0`) | No |
| 4xx (including 408, 429) | `HttpStatus(status)` | No |
| 5xx | `HttpStatus(status)` | Yes, while attempts remain |
| DNS, connect, I/O, timeout, TLS, connection-closed errors | `TransportError(redacted text)` | Yes, while attempts remain |
| Protocol errors, oversized responses, cancellation | `TransportError(redacted text)` | No |
| SSRF policy rejection, missing/empty secret, payload encoding failure | `Blocked(reason)` | No |

Backoff after failed attempt `n` (1-based) is `min(backoff_base_ms * 2^(n-1), 8 000)`:
with defaults, 500 ms before attempt 2 and 1 000 ms before attempt 3. The sleep polls `cancel`
every 25 ms and stops retrying when cancelled. No jitter is applied so tests are deterministic.

### Exactly one HTTP request per attempt

`ochart-net`'s pooled `HttpClient` transparently retries a request once when a reused keep-alive
connection fails with a protocol/I/O error. For a `POST` webhook that could duplicate a delivery
(and would hide the extra request from the delivery log). To guarantee one HTTP request per
logged attempt, `WebhookSender::deliver` creates a **fresh `HttpClient::new()` for every
attempt** and owns the retry loop itself. With `max_redirects = 0`, `ochart-net` follows no
redirect and never re-issues the request on a fresh pool; the local test server counts requests
to prove it (one request per successful delivery, one per 4xx, one per refused redirect, three
for an exhausted 5xx/transport delivery).

### App-side rule save: async validation and secret writes

Saving an alert rule never blocks the UI thread and performs **zero DNS, file-system or DPAPI
work on it**. The editor's Save handler performs only in-memory checks: trigger level parsing,
rule construction, URL syntax (`http`/`https` only, no userinfo, bounded length, syntactically
valid host, and SSRF range classification for IP-literal hosts unless local endpoints are opted
in) and whether the draft or existing rule carries a signing-secret id. The rule is then saved
immediately as enabled. For a rule with a webhook URL the app marks it `Pending` with a fresh
per-rule save-generation token and queues
`ValidateWebhook { rule_id, generation, url, secret_id, new_secret, allow_local }` to the named
`ochart-alert-save` worker. That worker runs the full `validate_webhook_url` resolve-then-check
first; only on success it either DPAPI-`store`s a new/changed secret or, when no new secret was
entered, calls `contains(secret_id)` to confirm the referenced blob still exists (a missing blob
reports the sanitized failure "webhook signing secret is missing; enter the secret again to save
this webhook" and disables the webhook). Secret removals queued by rule deletion or replacement
run on the same worker. Results return over a channel with the generation token and are applied
on the next app tick only when the token still matches the rule's latest save generation, the
rule still exists, and its webhook is still `Pending`; results from an earlier save/edit or for
a deleted rule are dropped silently (no state overwrite, toast, notification or error-log entry):

- **Valid:** the webhook is enabled (the rule list shows `Webhook: signed POST`).
- **Invalid:** the rule stays saved and active for chart alerts, the webhook is disabled (the
  rule list shows `Webhook disabled: <reason>`), and a warning toast plus notification-center
  entry are raised. Reasons are sanitized (host/scheme/range only - never URL path or query
  string, userinfo or secrets) and also written to the local error log. Triggers while the
  webhook is `Pending` or `Invalid` are not delivered; the alert log records
  `Blocked("webhook validation is pending")` or
  `Blocked("webhook disabled after URL validation failed")`.
- Rules loaded from disk at startup have no session validation entry and keep their saved
  webhook enabled; the delivery worker still re-validates the URL immediately before every
  attempt.

On shutdown the save worker is signalled and waited on for at most
`SAVE_WORKER_SHUTDOWN_WAIT_MS` = 500 ms; if an uncancellable system DNS lookup (or an injected
slow validator) is still blocked when that grace period expires, the worker thread is detached
and exits as soon as the call returns, so application exit never hangs on the lookup. Queued
jobs behind a shutdown signal are discarded.

Tests inject slow/recording `WebhookValidator` and `AlertSecretStore` implementations
(`AppOptions::with_webhook_validator` / `with_alert_secret_store`). They prove that saving,
ticking and drawing frames continue on the UI thread while DNS/DPAPI work is blocked on the
`ochart-alert-save` worker; that `validate`, `contains`, `store` and `remove` are all recorded
with thread ids and none runs on the UI thread; that a trigger while the webhook is `Pending`
records `Blocked("webhook validation is pending")`; that stale results from an earlier save or
for a deleted rule are ignored without phantom toasts/notifications; and that `App::shutdown`
returns within a bounded time while a validator is still blocked.

### Secret handling and redaction

- `SecretStore::get_secret(id) -> Option<String>` is the contract the application implements;
  `ochart-platform-windows` exposes the DPAPI `protect_secret`/`unprotect_secret` helpers and
  the app-side DPAPI-backed `SecretStore` (`DpapiSecretStore` in
  `apps/ochart/src/alerts_ui.rs`) stores protected blobs under `<app data>/secrets/<id>.bin`
  and resolves them on the delivery worker thread (wired in issue #23 part 2b; the alert state
  sidecar `workspace/alert-state.json` holds only the opaque secret id).
  `MemorySecretStore` exists for tests/headless harnesses and its `Debug` output lists ids
  only.
- Rules and `AlertState` store only `webhook_secret_id`; the secret value never enters the
  persisted state, events, log entries or error messages.
- Attempt details are sanitized before being stored: any occurrence of the secret is replaced
  with `[redacted]`, control characters are removed and the text is truncated to 240 bytes on a
  UTF-8 boundary. Response bodies are never read into the log. Webhook URLs (including query
  strings) are never placed in `AlertLogEntry`, `DeliveryAttempt` or error strings.
- `AlertEvent`'s `Debug` implementation prints `<configured>` instead of the webhook URL.
- The webhook URL itself is user configuration stored on the rule (`webhook_url`); query-string
  tokens in that URL are therefore present in persisted rule definitions and should be avoided in
  favour of the secret store. The URL is never written to the log.
- Attempt records use `DeliveryOutcome`: `Success { status }`, `HttpStatus(u16)`,
  `TransportError(String)` or `Blocked(String)`.

## Limits summary

| Limit | Value | Constant |
|---|---|---|
| Rules per engine | 1000 | `MAX_RULES` |
| Persisted dedupe keys | 4096 (oldest bar evicted first) | `MAX_DEDUPE_KEYS` |
| Persisted log entries | 512 (oldest evicted first) | `MAX_LOG_ENTRIES` |
| Delivery attempts stored per log entry | 8 | `MAX_RECORDED_DELIVERY_ATTEMPTS` |
| Delivery detail length | 240 bytes | `MAX_DELIVERY_DETAIL_LEN` |
| Rule id / secret id / webhook URL | 64 / 128 / 2048 bytes | `MAX_RULE_ID_LEN`, `MAX_SECRET_ID_LEN`, `MAX_WEBHOOK_URL_LEN` |
| Webhook attempts | 3 | `WEBHOOK_MAX_ATTEMPTS` |

## Orchestration and threading contract

1. The data layer delivers a validated `ClosedBar`; the app calls
   `engine.evaluate_closed(&series, &bar, now_ms)` (cheap, deterministic, no I/O; safe on the
   UI thread).
2. For each returned event the app raises the in-app notification / native toast and plays the
   rule's sound when `event.sound` is true.
3. If `event.webhook_url.is_some()`, the app checks the rule's session validation status:
   while it is `Pending` or `Invalid` no delivery is attempted and a `Blocked` attempt is
   applied to the log; otherwise the app queues a job for the `ochart-alert-webhook` worker
   that calls `WebhookSender::deliver(event, &secrets, &clock, &cancel)` and returns the
   attempts.
4. The app calls `engine.record_delivery(...)` (or `apply_delivery`) with the attempts and
   persists `engine.to_json()` through its own state file/workspace sidecar.
5. On restart the app loads the state with `AlertEngine::from_json`; duplicate closed bars are
   suppressed by the persisted dedupe keys and no old webhook is re-sent automatically.

Delivery semantics are **at-most-once per trigger across crashes** (a crash after trigger but
before the worker finishes loses that delivery; there is no persisted retry queue in v1) and
**bounded retries in-process** (only transport/5xx, at most 3 attempts). The engine never blocks
the UI thread.

## Tests and verification

Crate test suites (`cargo test -p ochart-alerts --locked`):

- `tests/engine.rs` (16 tests): touch vs cross (above/below/both, equality and starting-at-level),
  bootstrap, touch vs cross log kinds, duplicate bar closes and stale bars, older-bar dedupe,
  `once` vs `every_crossing`, explicit re-arm after restart, disabled rules and re-enable,
  `ignore_missed` gaps, `evaluate_missed` gaps, persisted dedupe across JSON restart, state
  sanitization and corruption rejection (schema version, malformed JSON, over-long delivery
  details, condition/kind mismatch, invalid series), log and dedupe eviction bounds (600-trigger
  log cap, 4100-key dedupe cap), rule validation and update/remove/limit behavior, delivery
  recording and redaction, secret-store redaction, deterministic replay.
- `tests/ssrf.rs` (6 tests): public IPv4/IPv6 targets, scheme and syntax rejection, userinfo
  rejection, loopback/private/shared/link-local/documentation/unique-local/multicast/unspecified/
  broadcast/reserved ranges for IPv4, IPv6 and IPv4-mapped/compatible forms, `allow_local`
  behavior, resolve-then-check on `localhost`, unresolvable host errors and proof that errors
  never echo query or path.
- `tests/webhook.rs` (16 tests, local `std::net::TcpListener` server on `127.0.0.1:0`):
  exactly one signed delivery per eligible bar through `AlertEngine` + `WebhookSender` with
  signature and payload verification, duplicate suppression, no duplicate after simulated
  restart, 2xx without retry (200/201/204), 5xx retried then success, 5xx exhaustion at 3
  attempts, no retry on 400/404/429, refused redirects (3xx with `Location`) and 3xx without
  `Location`, transport retries (connection refused) up to 3 attempts, timeout as transport
  failure, non-retried protocol errors with redacted secret echo, missing secret/id/empty secret
  blocked without network, SSRF block + `allow_local` opt-in + ws rejected, exponential backoff
  schedule and caps, config bounds, cancellation during backoff, pre-cancelled token, wire header
  constants.
- Unit tests in `signing.rs` and `ssrf.rs` (6 tests): independent .NET HMAC-SHA-256 vector,
  tamper detection, uppercase hex, timestamp tolerance, FIPS/RFC-style wrong-secret cases, and IP
  range classification tables.

## Deviations and notes

- `evaluate_closed` takes an explicit `now_ms: i64` wall-clock timestamp (UTC epoch ms) instead
  of reading a hidden clock, keeping evaluation deterministic and testable. Webhook attempt
  timestamps and signatures use the injected `AlertClock` (`SystemAlertClock` in production).
- Webhook I/O is separate from evaluation: `evaluate_closed` returns `AlertEvent` values and the
  app records delivery results through `record_delivery`/`apply_delivery` after running
  `WebhookSender::deliver` on an I/O thread. `AlertLogEntry::condition` is
  `Option<AlertCondition>` (`None` for `missed_offline` entries).
- HMAC-SHA-256 uses the existing public `ochart_storage::crypto` module (no new crypto crates
  and no duplicate implementation). The alerts crate adds only `serde`/`serde_json` and depends on
  `ochart-core`, `ochart-net` and `ochart-storage`, all within the approved boundary rules.
- The storage workspace `AlertRecord` remains untouched; the application maps workspace alert
  definitions to `AlertRule` and stores alerts runtime state (statuses, dedupe keys, log) via
  `AlertEngine::to_json`/from_json outside `WorkspaceDocument`.
- Protocol errors (malformed HTTP responses) and cancellations are not retried; only DNS/
  connect/I/O/timeout/TLS/connection-closed transport failures and 5xx responses are retried.
- The retry network attempt count is bounded by 3 and the delivery log records every attempt;
  DNS rebinding TOCTOU remains as described above.
