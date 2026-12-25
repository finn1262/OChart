# ADR 0002 (spike C) - Network foundation: own HTTP/1.1 + RFC 6455 WebSocket over SChannel TLS

- **Status:** Implemented in the issue #18 workstream (closes M0 spike C, issue #5); pending independent review and merge
- **Date:** 2026-12-25
- **Related:** issue #18 (M4 `ochart-net`), issue #5 (M0 spike C), ADR 0001 (architecture, crate boundaries, D8 allowlist), ADR 0004 (keyless-first data sources), `plan.md` M0 and M4

## Context

`plan.md` M0 spike C requires proving TLS + WebSocket connectivity to a public venue on the pinned toolchain
(`1.100.1-x86_64-pc-windows-gnu`) before M1. D8 allows TLS either through `rustls` + the platform certificate
store or through Windows SChannel via the `windows` crate (already the approved foundation for Win32/WinRT/D3D11/
DirectWrite). The M4 `ochart-net` workstream (issue #18) must deliver our own HTTP/1.1 and RFC 6455 WebSocket
clients on top of that TLS foundation without adding any runtime dependency beyond the D8 allowlist.

Constraints from AGENTS.md and the round-1 agent guide:

- No new external runtime crates beyond `windows` 0.101.0 (already cached for the workspace); SHA-1, base64 and
  WebSocket handshake logic are implemented in-crate with `std` only.
- TLS certificate verification is always on; no insecure escape hatch.
- `unsafe` is allowed only in approved backend crates with `// SAFETY:` comments; the public API stays safe.
- Deterministic tests use local mock servers only; real venue responses stay in opt-in live smoke tests outside the
  gate and are never committed.

## Decision

**Use Windows SChannel directly through the `windows` crate (FFI in `ochart-net`) as the TLS foundation; do not
add `rustls`.**

- `crates/ochart-net/Cargo.toml` depends on `windows = "0.101.0"` with `default-features = false` and features
  `std`, `Win32_Foundation`, `Win32_Security_Authentication_Identity`, `Win32_Security_Credentials`,
  `Win32_Security_Cryptography`. No other runtime dependency is added (`Cargo.lock` only gains the `windows`
  0.101.0 family already approved and cached).
- `xtask/src/boundary.rs` adds `ochart-net` to `BACKEND_CRATES` (the existing `windows` allowance for
  `ochart-net` was already in `CRATE_RULES`); every file in `ochart-net` that uses `unsafe` carries
  `// SAFETY:` comments, and unsafe FFI is confined to `src/tls.rs` and `src/random.rs`.
- TLS credentials are acquired with the `Microsoft Unified Security Protocol Provider` package and
  `SCHANNEL_CRED` version 4 using `SCH_CRED_AUTO_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS |
  SCH_USE_STRONG_CRYPTO`. `SCH_CRED_NO_SERVERNAME_CHECK` and `SCH_CRED_MANUAL_CRED_VALIDATION` are never set:
  the target host is passed to `InitializeSecurityContextW` as `pszTargetName`, so SChannel validates the chain,
  expiry and host name against the Windows trust store on every connection.
- `InitializeSecurityContextW` requests `ISC_REQ_ALLOCATE_MEMORY | ISC_REQ_CONFIDENTIALITY |
  ISC_REQ_EXTENDED_ERROR | ISC_REQ_REPLAY_DETECT | ISC_REQ_SEQUENCE_DETECT | ISC_REQ_STREAM`.
- Secure randomness (WebSocket keys and frame masks) uses `BCryptGenRandom` with
  `BCRYPT_USE_SYSTEM_PREFERRED_RNG`.

### SChannel integration notes (implemented and verified)

1. **Handshake state.** The first `InitializeSecurityContextW` call passes `phContext = NULL` and a zeroed
   `phNewContext` handle; later calls pass that handle as `phContext` and `phNewContext = NULL`. From the second
   call on, the input descriptor must contain **two** `SecBuffer` entries: `SECBUFFER_TOKEN` with the server bytes
   plus a zeroed `SECBUFFER_EMPTY` slot.
2. **Unprocessed input (`SECBUFFER_EXTRA`).** When SChannel consumes only part of the input, it turns the empty slot
   into `SECBUFFER_EXTRA` and sets `cbBuffer` to the number of unconsumed bytes, which are the **tail** of the
   original input buffer; `pvBuffer` is not dereferenced. `SEC_I_CONTINUE_NEEDED` with an output token means the
   previous token was fully consumed (clear the buffer and read the next flight). `SEC_E_INCOMPLETE_MESSAGE` leaves
   the input intact, so the next socket read appends to the same buffer. Output tokens allocated under
   `ISC_REQ_ALLOCATE_MEMORY` are copied and freed with `FreeContextBuffer`.
3. **Record protection.** `QueryContextAttributesW(SECPKG_ATTR_STREAM_SIZES)` provides header/trailer/max-message
   sizes. Writes encrypt each chunk (up to `cbMaximumMessage`) in one contiguous buffer laid out as
   `[STREAM_HEADER | DATA | STREAM_TRAILER]` with `EncryptMessage`. Reads pass the ciphertext buffer as one
   `SECBUFFER_DATA` plus **three** `SECBUFFER_EMPTY` slots (Schannel requires four buffers) to `DecryptMessage`;
   decrypted plaintext and any `SECBUFFER_EXTRA` remainder are located by pointer offset into that single buffer.
   `SEC_I_CONTEXT_EXPIRED` maps to end of stream; `SEC_I_RENEGOTIATE` feeds the extra bytes back through the
   handshake loop.
4. **Shutdown.** `ApplyControlToken(SCHANNEL_SHUTDOWN)` followed by `InitializeSecurityContextW` emits the TLS
   `close_notify`, written best-effort with a 250 ms cap; handles are released by RAII (`DeleteSecurityContext`,
   `FreeCredentialsHandle`).
5. **Error mapping.** SChannel `HRESULT`s become `NetErrorKind::Tls` with the hex code and a name where known
   (for example `SEC_E_WRONG_PRINCIPAL` 0x80090322, `SEC_E_UNTRUSTED_ROOT` 0x80090325, `SEC_E_CERT_EXPIRED`
   0x80090328, `SEC_E_MESSAGE_ALTERED` 0x8009030F, `SEC_E_DECRYPT_FAILURE` 0x80090330).
6. All socket reads/writes use a 20 ms socket timeout slice and poll the caller's `CancelToken` and deadline, so
   connect, handshake, HTTP exchange and WebSocket reads are cancellable and time-bounded without extra threads.

### HTTP/1.1 and RFC 6455 client surface (crate `ochart-net`)

- `Url` / `UrlScheme`: strict parsing for `http`, `https`, `ws`, `wss` with default ports, fragment stripping,
  userinfo rejection, IPv6 literal support and RFC 3986 relative `join` for redirects.
- `HttpClient` / `HttpRequest` / `HttpResponse`: blocking `GET`/`POST`, caller headers (CR/LF injection and
  managed headers rejected), keep-alive pool (one idle connection per origin, at most 8 idle, 30 s idle timeout,
  one transparent retry when a reused connection is stale), `Content-Length`, `Transfer-Encoding: chunked`
  (chunk extensions, trailers), close-delimited and HTTP/1.0 bodies, 1xx skipping, bounded redirects
  (301/302/303 switch POST to GET, 307/308 preserve method and body, cross-origin redirects drop
  `Authorization`/`Cookie`/`Proxy-Authorization`, https to http downgrade refused, non-HTTP targets refused),
  total deadline across connect/TLS/redirects, cancellation, 64 KiB response-header cap, 128-header cap and a
  configurable response-body cap (default 16 MiB). Conflicting/duplicate `Content-Length`, `Transfer-Encoding`
  together with `Content-Length`, and non-chunked transfer codings are protocol errors.
- `WebSocket` / `connect_websocket` / `connect_websocket_with_config`: RFC 6455 opening handshake with own
  SHA-1 + base64 `Sec-WebSocket-Accept` validation, `Upgrade: websocket` and `Connection: Upgrade` token checks,
  rejection of unrequested extensions/subprotocols, client masking with fresh random keys per frame, text and
  binary messages, 16-bit and 64-bit lengths, fragmentation reassembly across calls, interleaved Ping/Pong/Close
  control frames (Ping is answered with Pong automatically and also returned), 10 valid close-code classes with
  echo of the peer close, configurable per-frame cap (default 4 MiB, enforced from the frame header before
  allocation) and reassembled-message cap (default 16 MiB), strict rejection of masked server frames, reserved
  bits, unknown opcodes, fragmented or oversized control frames and invalid UTF-8.
- `CancelToken` (Arc<AtomicBool>), `RetryPolicy` (capped exponential backoff with injectable `JitterSource` and
  deterministic `XorShift64`), `RateLimiter` (token bucket with injectable `Clock` and `Waiter`;
  `SystemClock`/`SystemWaiter` for production) and `TlsStream::connect` (blocking SChannel stream).

## Verification evidence

All commands run from `E:\AI Vault\OChart\worktrees\18-net` (worktree of `app/`) on 2026-12-25 with
`$env:CARGO_HOME="E:\cargo-home"; $env:Path="E:\tools\bin;$env:Path"` on the pinned
`1.100.1-x86_64-pc-windows-gnu` toolchain.

### Spike C live smoke (opt-in, outside the gate)

Command (PowerShell):

```powershell
$env:OCHART_LIVE_SMOKE="1"
cargo test -p ochart-net --test live_smoke --offline -- --ignored --nocapture --test-threads=1
```

Real output:

```text
running 2 tests
test live_https_get_binance_server_time ... live smoke OK https url=https://data-api.binance.vision/api/v3/time status=200 bytes=28 elapsed_ms=410
ok
test live_tls_websocket_binance_kline ... live smoke OK websocket url=wss://data-stream.binance.vision/ws/btcusdt@kline_1m kind=text frame_bytes=329 kline_json=true symbol=BTCUSDT elapsed_ms=914
ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.33s
```

- `live_tls_websocket_binance_kline` connects with `wss://` over SChannel, sends the RFC 6455 upgrade, validates
  `Sec-WebSocket-Accept`, reads one text frame, confirms JSON-shape fields (`"e":"kline"`, `"s":"BTCUSDT"`,
  `"k":{`) and never prints or stores the payload. It tries
  `wss://data-stream.binance.vision/ws/btcusdt@kline_1m` first and falls back to
  `wss://stream.binance.com:9443/ws/btcusdt@kline_1m`; the primary endpoint succeeded (no fallback needed).
- `live_https_get_binance_server_time` proves the HTTPS path (same SChannel stream) against
  `https://data-api.binance.vision/api/v3/time`.
- `elapsed_ms` is wall-clock for that run and varies per run. The payload itself is not committed or logged.

Certificate-validation negative smoke (proves host-name checking is active):

```powershell
$env:OCHART_LIVE_SMOKE="1"
cargo test -p ochart-net --lib --offline -- --ignored --nocapture live_tls_rejects
```

Real output:

```text
running 1 test
live smoke OK tls-hostname-mismatch rejected: tls: TLS handshake failed: SEC_E_WRONG_PRINCIPAL (0x80090322)
test tls::tests::live_tls_rejects_certificate_hostname_mismatch ... ok
```

The test opens TCP to `data-stream.binance.vision:443` but passes `wrong-host.invalid` as the SChannel target
name; the handshake is rejected with `SEC_E_WRONG_PRINCIPAL`.

### Deterministic gates (no internet)

- `cargo test -p ochart-net --offline`: 22 library unit tests + 2 doc tests + 18 HTTP integration tests + 18
  WebSocket integration tests passed, 0 failed; 3 opt-in live tests are ignored by default
  (`tests/live_smoke.rs` x2, `tls::tests::live_tls_rejects_certificate_hostname_mismatch`). Tests cover SHA-1
  and base64 RFC vectors, URL parsing/joining, retry/backoff/jitter bounds, token-bucket refill/slicing/cancel,
  every SChannel error path reachable locally (TLS handshake against a plaintext mock server, local mock HTTP
  servers for chunked/content-length/redirect/pooling/oversize/timeout/cancel/malformed responses, local mock
  WebSocket servers for handshake/frames/fragmentation/ping/pong/close/oversize/protocol violations).
- `cargo xtask check`: see the issue #18 PR body for the exact final run output (fmt, clippy `-D warnings`,
  workspace tests, boundary check, `cargo deny`, gitleaks).

## Consequences and limitations

- **Verdict: spike C passes.** A TLS WebSocket on the pinned `x86_64-pc-windows-gnu` toolchain works through
  SChannel with `windows` 0.101.0; no `rustls` dependency is needed, so the D8 native foundation is smaller.
- `ochart-net` is now an approved backend crate in `xtask/src/boundary.rs`; unsafe FFI is limited to
  `src/tls.rs` (SChannel) and `src/random.rs` (`BCryptGenRandom`) with `// SAFETY:` comments, and the public
  API is safe. ADR 0001 is updated with the SChannel choice.
- **Windows-only TLS:** `TlsStream` requires SChannel; a future Linux/macOS port (post-1.0) must add a backend
  behind the same `Conn` abstraction.
- **Certificate validation scope:** chain, expiry and host name use Schannel's default validation against the
  Windows trust store; revocation (CRL/OCSP) checking is not enabled, there is no certificate pinning, no custom
  root store and no client-certificate support. TLS 1.2 was negotiated live; the legacy `SCHANNEL_CRED` path with
  `SCH_USE_STRONG_CRYPTO` leaves protocol selection to SChannel (no explicit TLS 1.3 `SCH_CREDENTIALS` config).
- **TLS truncation:** a TCP close without `close_notify` is surfaced as end of stream (SChannel cannot
  authenticate EOF); close-delimited HTTP bodies and WebSocket EOF therefore rely on higher-level framing and
  size caps.
- **HTTP scope:** HTTP/1.1 only (no HTTP/2), no proxies, no compression codings, no `Expect: 100-continue`, no
  HEAD/PUT/DELETE, no cookie jar, no automatic redirects to a different scheme family. SSRF/loopback policy is
  the caller's responsibility (`ochart-alerts` for webhooks per AGENTS.md section 6).
- **WebSocket scope:** no extensions (`permessage-deflate`) or subprotocol negotiation; no automatic reconnect
  (callers combine `RetryPolicy` + a new `connect_websocket`); `read_message` has no implicit read timeout and
  relies on the `CancelToken` passed at connect; `close()` sends the Close frame and marks the socket closed
  without blocking for the peer's Close reply.
- **Live smoke is outside CI:** the venue endpoint can be blocked by region or change shape; the deterministic
  gate never depends on it.
