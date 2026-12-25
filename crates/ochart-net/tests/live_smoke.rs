//! Opt-in live network smoke tests for M0 spike C (TLS WebSocket + HTTPS over SChannel).
//!
//! These tests are ignored by default and never run in the regular gate. They
//! contact public keyless market-data endpoints, validate only payload shape and
//! never write venue data anywhere.
//!
//! Run with PowerShell:
//! `$env:OCHART_LIVE_SMOKE="1"; cargo test -p ochart-net --test live_smoke -- --ignored --nocapture`

use std::sync::mpsc;
use std::time::{Duration, Instant};

use ochart_net::{
    CancelToken, HttpClient, HttpRequest, NetError, NetErrorKind, Url, WsMessage, connect_websocket,
};

const PRIMARY_WS: &str = "wss://data-stream.binance.vision/ws/btcusdt@kline_1m";
const FALLBACK_WS: &str = "wss://stream.binance.com:9443/ws/btcusdt@kline_1m";
const LIVE_HTTPS: &str = "https://data-api.binance.vision/api/v3/time";

fn live_enabled() -> bool {
    std::env::var("OCHART_LIVE_SMOKE").as_deref() == Ok("1")
}

fn watchdog(cancel: &CancelToken, seconds: u64) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let token = cancel.clone();
    let handle = std::thread::spawn(move || {
        if done_rx.recv_timeout(Duration::from_secs(seconds)).is_err() {
            token.cancel();
        }
    });
    (done_tx, handle)
}

#[test]
#[ignore = "opt-in live network smoke: set OCHART_LIVE_SMOKE=1 and pass --ignored"]
fn live_https_get_binance_server_time() {
    if !live_enabled() {
        eprintln!("skipped: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let started = Instant::now();
    let url = Url::parse(LIVE_HTTPS).expect("valid URL");
    let request = HttpRequest::get(url).with_timeout_ms(15_000);
    let client = HttpClient::new();
    let response = client
        .send(&request, &CancelToken::new())
        .expect("HTTPS GET over SChannel succeeds");
    assert_eq!(response.status, 200);
    let body = response.text().expect("UTF-8 body");
    assert!(
        body.starts_with('{') && body.contains("\"serverTime\":"),
        "unexpected body shape: {body}"
    );
    println!(
        "live smoke OK https url={LIVE_HTTPS} status={} bytes={} elapsed_ms={}",
        response.status,
        response.body.len(),
        started.elapsed().as_millis()
    );
}

#[test]
#[ignore = "opt-in live network smoke: set OCHART_LIVE_SMOKE=1 and pass --ignored"]
fn live_tls_websocket_binance_kline() {
    if !live_enabled() {
        eprintln!("skipped: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let mut failures = Vec::new();
    for raw in [PRIMARY_WS, FALLBACK_WS] {
        let started = Instant::now();
        match live_kline_once(raw) {
            Ok(summary) => {
                println!(
                    "live smoke OK websocket url={raw} {summary} elapsed_ms={}",
                    started.elapsed().as_millis()
                );
                return;
            }
            Err(error) => failures.push(format!("{raw}: {error}")),
        }
    }
    panic!(
        "all live WebSocket endpoints failed: {}",
        failures.join(" | ")
    );
}

fn live_kline_once(raw: &str) -> Result<String, NetError> {
    let url = Url::parse(raw)?;
    let cancel = CancelToken::new();
    let (done_tx, watchdog_handle) = watchdog(&cancel, 20);
    let result = (|| {
        let mut socket = connect_websocket(&url, &[], 15_000, &cancel)?;
        let message = socket.read_message()?;
        let _ = socket.close();
        match message {
            WsMessage::Text(text) => {
                let shape_ok = text.starts_with('{')
                    && text.ends_with('}')
                    && text.contains("\"e\":\"kline\"")
                    && text.contains("\"s\":\"BTCUSDT\"")
                    && text.contains("\"k\":{");
                if !shape_ok {
                    return Err(NetError::new(
                        NetErrorKind::Protocol,
                        "received text frame is not a Binance kline JSON event",
                    ));
                }
                Ok(format!(
                    "kind=text frame_bytes={} kline_json=true symbol=BTCUSDT",
                    text.len()
                ))
            }
            other => Err(NetError::new(
                NetErrorKind::Protocol,
                format!("unexpected first message: {other:?}"),
            )),
        }
    })();
    let _ = done_tx.send(());
    let _ = watchdog_handle.join();
    result
}
