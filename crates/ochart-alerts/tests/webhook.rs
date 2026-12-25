//! Local webhook test-server integration tests for signed delivery, retries, SSRF and restart
//! idempotence (issue #24).
//!
//! Every test binds a std TcpListener on 127.0.0.1:0, records the raw HTTP requests it receives
//! and replies from a script. Nothing here touches the public internet.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ochart_alerts::{
    AlertClock, AlertCondition, AlertDirection, AlertEngine, AlertEvent, AlertLogKind, AlertRule,
    AlertSeriesKey, DeliveryAttempt, DeliveryOutcome, MemorySecretStore, SecretStore,
    WEBHOOK_SIGNATURE_HEADER, WEBHOOK_TIMESTAMP_HEADER, WebhookConfig, WebhookPayload,
    WebhookSender, verify_webhook_signature, verify_webhook_signature_at,
};
use ochart_core::{ClosedBar, SeriesKey, Timeframe};
use ochart_net::CancelToken;

const SECRET: &str = "local-test-webhook-secret";

fn series() -> SeriesKey {
    SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("valid series")
}

fn alert_series() -> AlertSeriesKey {
    AlertSeriesKey::from_series_key(&series())
}

fn bar(minute: i64, close: f64) -> ClosedBar {
    ClosedBar::new(minute * 60_000, close, close + 1.0, close - 1.0, close, 1.0).expect("valid bar")
}

fn sample_event(url: Option<&str>, secret_id: Option<&str>) -> AlertEvent {
    AlertEvent {
        rule_id: "r1".to_owned(),
        series: alert_series(),
        bar_time: 60_000,
        condition: AlertCondition::CrossAbove,
        price: 101.5,
        level: 100.0,
        triggered_at_ms: 1_700_000_000_000,
        sound: true,
        webhook_url: url.map(str::to_owned),
        webhook_secret_id: secret_id.map(str::to_owned),
    }
}

fn test_config() -> WebhookConfig {
    WebhookConfig {
        timeout_ms: 2_000,
        max_attempts: 3,
        backoff_base_ms: 0,
        allow_local: true,
        max_response_bytes: 16 * 1024,
    }
}

fn fixed_clock(now_ms: i64) -> FixedClock {
    FixedClock { now_ms }
}

#[derive(Clone, Copy)]
struct FixedClock {
    now_ms: i64,
}

impl AlertClock for FixedClock {
    fn now_unix_ms(&self) -> i64 {
        self.now_ms
    }
}

fn secrets_with(secret: &str) -> MemorySecretStore {
    let mut secrets = MemorySecretStore::new();
    secrets.insert("hook-secret", secret);
    secrets
}

// ---------------------------------------------------------------------------------------------
// Local HTTP test server
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct RecordedRequest {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
enum Reply {
    Status(u16),
    StatusWithLocation { status: u16, location: &'static str },
    DelayMs(u64, u16),
    Raw(&'static str),
}

struct TestServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(script: Vec<Reply>) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind local test listener");
        listener
            .set_nonblocking(true)
            .expect("set listener nonblocking");
        let addr = listener.local_addr().expect("listener address");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let requests_thread = Arc::clone(&requests);
        let stop_thread = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            let mut next_reply = 0usize;
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _peer)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let mut stream = stream;
                        let Some(request) = read_request(&mut stream) else {
                            continue;
                        };
                        requests_thread
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .push(request);
                        let reply = script
                            .get(next_reply)
                            .copied()
                            .unwrap_or(Reply::Status(200));
                        next_reply = next_reply.saturating_add(1);
                        write_reply(&mut stream, reply);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn request_count(&self) -> usize {
        self.requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    fn wait_for_requests(&self, count: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.request_count() >= count {
                return true;
            }
            thread::sleep(Duration::from_millis(2));
        }
        self.request_count() >= count
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn read_request(stream: &mut TcpStream) -> Option<RecordedRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        if let Some(position) = find_header_end(&buffer) {
            break position;
        }
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.len() > 64 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?.to_owned();
    let target = request_line.next()?.to_owned();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buffer[header_end + 4..].to_vec();
    while body.len() < content_length {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(content_length);
    Some(RecordedRequest {
        method,
        target,
        headers,
        body,
    })
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        302 => "Found",
        307 => "Temporary Redirect",
        400 => "Bad Request",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

fn write_http(stream: &mut TcpStream, status: u16, extra_headers: &[(&str, &str)], body: &[u8]) {
    let body = if status == 204 { &[][..] } else { body };
    let mut response = format!(
        "HTTP/1.1 {status} {}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n",
        reason_phrase(status),
        body.len()
    );
    for (name, value) in extra_headers {
        response.push_str(name);
        response.push_str(": ");
        response.push_str(value);
        response.push_str("\r\n");
    }
    response.push_str("\r\n");
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
}

fn write_reply(stream: &mut TcpStream, reply: Reply) {
    match reply {
        Reply::Status(status) => write_http(stream, status, &[], b"{}"),
        Reply::StatusWithLocation { status, location } => {
            write_http(stream, status, &[("Location", location)], b"moved")
        }
        Reply::DelayMs(delay_ms, status) => {
            thread::sleep(Duration::from_millis(delay_ms));
            write_http(stream, status, &[], b"slow");
        }
        Reply::Raw(raw) => {
            let _ = stream.write_all(raw.as_bytes());
            let _ = stream.flush();
            let _ = stream.shutdown(Shutdown::Write);
        }
    }
}

fn assert_attempts_success(attempts: &[DeliveryAttempt], status: u16) {
    assert_eq!(
        attempts.len(),
        1,
        "exactly one attempt expected: {attempts:?}"
    );
    assert_eq!(
        attempts[0],
        DeliveryAttempt::new(1, 1_700_000_000_000, DeliveryOutcome::Success { status })
    );
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[test]
fn engine_delivers_exactly_one_signed_webhook_per_eligible_bar_across_restart() {
    let server = TestServer::start(Vec::new()); // all 200 OK
    let sender = WebhookSender::with_config(test_config()).expect("valid config");
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    let series = series();
    let hook_url = server.url("/hooks/alert?token=url-query-token");

    let mut engine = AlertEngine::new();
    let rule = AlertRule::new("btc-up", alert_series(), 100.0, AlertDirection::Above)
        .expect("valid rule")
        .with_webhook(hook_url.clone(), "hook-secret");
    engine.add_rule(rule).expect("add rule");
    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    assert_eq!(server.request_count(), 0);

    let events = engine.evaluate_closed(&series, &bar(1, 101.0), 2_000);
    assert_eq!(events.len(), 1);
    let first = &events[0];
    let attempts = sender.deliver(first, &secrets, &clock, &cancel);
    assert_attempts_success(&attempts, 200);
    assert!(engine.apply_delivery(first, attempts.clone()));
    assert!(server.wait_for_requests(1, Duration::from_secs(2)));
    assert_eq!(server.request_count(), 1);

    // Inspect the raw request: method, target, headers, signature and JSON payload.
    let request = server.requests().remove(0);
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, "/hooks/alert?token=url-query-token");
    assert_eq!(
        request.headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
    let timestamp = request
        .headers
        .get("x-ochart-timestamp")
        .expect("timestamp header")
        .clone();
    assert_eq!(timestamp, "1700000000000");
    let signature = request
        .headers
        .get("x-ochart-signature")
        .expect("signature header")
        .clone();
    assert!(signature.starts_with("sha256="));
    assert_eq!(signature.len(), "sha256=".len() + 64);
    assert!(verify_webhook_signature(
        SECRET,
        &timestamp,
        &signature,
        &request.body
    ));
    assert_eq!(
        verify_webhook_signature_at(
            SECRET,
            &timestamp,
            &signature,
            &request.body,
            1_700_000_000_000,
            0
        ),
        Ok(())
    );
    assert!(!verify_webhook_signature(
        "wrong-secret",
        &timestamp,
        &signature,
        &request.body
    ));
    let payload: WebhookPayload =
        serde_json::from_slice(&request.body).expect("payload is valid JSON");
    assert_eq!(payload, WebhookPayload::from_event(first));
    assert_eq!(payload.schema_version, 1);
    assert_eq!(payload.event, "alert_triggered");
    assert_eq!(payload.rule_id, "btc-up");
    assert_eq!(payload.series, alert_series());
    assert_eq!(payload.condition, AlertCondition::CrossAbove);
    assert_eq!(payload.price, 101.0);
    assert_eq!(payload.level, 100.0);
    assert_eq!(payload.bar_time, 60_000);
    assert_eq!(payload.triggered_at_ms, 2_000);
    assert_eq!(
        payload.message,
        "DEMO BTCUSD (1m) alert: close 101 crossed above 100"
    );
    let body_text = String::from_utf8_lossy(&request.body);
    assert!(!body_text.contains(SECRET));
    assert!(!body_text.contains("url-query-token"));
    assert!(!body_text.contains("hook-secret"));

    // Delivery is recorded on the triggered log entry.
    let triggered: Vec<_> = engine
        .log()
        .iter()
        .filter(|entry| entry.kind == AlertLogKind::Triggered)
        .collect();
    assert_eq!(triggered.len(), 1);
    assert_eq!(triggered[0].delivery, attempts);

    // Duplicate bar close: no second event, no second HTTP request.
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 101.0), 2_100)
            .is_empty()
    );
    assert_eq!(server.request_count(), 1);

    // Another eligible bar delivers exactly one more request.
    assert!(
        engine
            .evaluate_closed(&series, &bar(2, 99.0), 3_000)
            .is_empty()
    );
    let second = engine.evaluate_closed(&series, &bar(3, 101.0), 4_000);
    assert_eq!(second.len(), 1);
    let attempts = sender.deliver(&second[0], &secrets, &clock, &cancel);
    assert_attempts_success(&attempts, 200);
    assert!(engine.apply_delivery(&second[0], attempts));
    assert!(server.wait_for_requests(2, Duration::from_secs(2)));
    assert_eq!(server.request_count(), 2);

    // Simulated restart: persisted dedupe state suppresses re-delivery of old bars.
    let persisted = engine.to_json().expect("serialize engine");
    assert!(!persisted.contains(SECRET));
    let mut restored = AlertEngine::from_json(&persisted).expect("restore engine");
    assert!(
        restored
            .evaluate_closed(&series, &bar(3, 101.0), 4_100)
            .is_empty()
    );
    assert!(
        restored
            .evaluate_closed(&series, &bar(1, 101.0), 4_200)
            .is_empty()
    );
    assert_eq!(server.request_count(), 2);
    let log_json = serde_json::to_string(restored.log()).expect("serialize log");
    assert!(!log_json.contains(SECRET));
    assert!(!log_json.contains("url-query-token"));
    assert!(!log_json.contains("hook-secret"));
    assert!(
        restored
            .log()
            .iter()
            .filter(|entry| entry.kind == AlertLogKind::SuppressedDuplicate)
            .count()
            >= 2
    );

    // After restart, a new crossing bar still triggers exactly one delivery.
    assert!(
        restored
            .evaluate_closed(&series, &bar(4, 99.0), 5_000)
            .is_empty()
    );
    let third = restored.evaluate_closed(&series, &bar(5, 101.0), 6_000);
    assert_eq!(third.len(), 1);
    let attempts = sender.deliver(&third[0], &secrets, &clock, &cancel);
    assert_attempts_success(&attempts, 200);
    assert!(server.wait_for_requests(3, Duration::from_secs(2)));
    assert_eq!(server.request_count(), 3);
}

#[test]
fn any_2xx_status_is_success_without_retry() {
    let server = TestServer::start(vec![Reply::Status(204), Reply::Status(201)]);
    let sender = WebhookSender::with_config(test_config()).expect("valid config");
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    let event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));

    let first = sender.deliver(&event, &secrets, &clock, &cancel);
    assert_attempts_success(&first, 204);
    let second = sender.deliver(&event, &secrets, &clock, &cancel);
    assert_attempts_success(&second, 201);
    assert_eq!(server.request_count(), 2);
}

#[test]
fn retries_only_5xx_and_succeeds_on_third_attempt() {
    let server = TestServer::start(vec![
        Reply::Status(503),
        Reply::Status(500),
        Reply::Status(200),
    ]);
    let sender = WebhookSender::with_config(test_config()).expect("valid config");
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    let event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));

    let attempts = sender.deliver(&event, &secrets, &clock, &cancel);
    assert_eq!(
        attempts,
        vec![
            DeliveryAttempt::new(1, 1_700_000_000_000, DeliveryOutcome::HttpStatus(503)),
            DeliveryAttempt::new(2, 1_700_000_000_000, DeliveryOutcome::HttpStatus(500)),
            DeliveryAttempt::new(
                3,
                1_700_000_000_000,
                DeliveryOutcome::Success { status: 200 }
            ),
        ]
    );
    assert_eq!(server.request_count(), 3);
    // Every retry is a complete, signed POST.
    for request in server.requests() {
        assert_eq!(request.method, "POST");
        let timestamp = request
            .headers
            .get("x-ochart-timestamp")
            .expect("timestamp");
        let signature = request
            .headers
            .get("x-ochart-signature")
            .expect("signature");
        assert!(verify_webhook_signature(
            SECRET,
            timestamp,
            signature,
            &request.body
        ));
    }
}

#[test]
fn stops_after_three_failed_attempts_on_5xx() {
    let server = TestServer::start(vec![
        Reply::Status(500),
        Reply::Status(502),
        Reply::Status(503),
        Reply::Status(200),
    ]);
    let sender = WebhookSender::with_config(test_config()).expect("valid config");
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    let event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));

    let attempts = sender.deliver(&event, &secrets, &clock, &cancel);
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts[0].outcome, DeliveryOutcome::HttpStatus(500));
    assert_eq!(attempts[1].outcome, DeliveryOutcome::HttpStatus(502));
    assert_eq!(attempts[2].outcome, DeliveryOutcome::HttpStatus(503));
    // The fourth (200) scripted reply is never requested.
    assert_eq!(server.request_count(), 3);
}

#[test]
fn no_retry_on_4xx_responses() {
    for status in [400u16, 404, 429] {
        let server = TestServer::start(vec![Reply::Status(status), Reply::Status(200)]);
        let sender = WebhookSender::with_config(test_config()).expect("valid config");
        let secrets = secrets_with(SECRET);
        let clock = fixed_clock(1_700_000_000_000);
        let cancel = CancelToken::new();
        let event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));

        let attempts = sender.deliver(&event, &secrets, &clock, &cancel);
        assert_eq!(
            attempts,
            vec![DeliveryAttempt::new(
                1,
                1_700_000_000_000,
                DeliveryOutcome::HttpStatus(status)
            )],
            "status {status}"
        );
        assert_eq!(server.request_count(), 1, "status {status}");
    }
}

#[test]
fn redirects_are_refused_without_retry() {
    // 302 with Location: ochart-net refuses to follow because max_redirects is 0.
    let server = TestServer::start(vec![
        Reply::StatusWithLocation {
            status: 302,
            location: "/elsewhere",
        },
        Reply::Status(200),
    ]);
    let sender = WebhookSender::with_config(test_config()).expect("valid config");
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    let event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));

    let attempts = sender.deliver(&event, &secrets, &clock, &cancel);
    assert_eq!(attempts.len(), 1);
    match &attempts[0].outcome {
        DeliveryOutcome::Blocked(reason) => {
            assert!(reason.contains("redirect refused"), "{reason}");
            assert!(!reason.contains(SECRET));
        }
        other => panic!("expected blocked redirect, got {other:?}"),
    }
    assert_eq!(server.request_count(), 1);
    assert_eq!(server.requests()[0].target, "/hook");

    // 3xx without Location is a plain non-2xx HTTP status, also never retried.
    let server = TestServer::start(vec![Reply::Status(307), Reply::Status(200)]);
    let attempts = sender.deliver(
        &sample_event(Some(&server.url("/hook")), Some("hook-secret")),
        &secrets,
        &clock,
        &cancel,
    );
    assert_eq!(
        attempts,
        vec![DeliveryAttempt::new(
            1,
            1_700_000_000_000,
            DeliveryOutcome::HttpStatus(307)
        )]
    );
    assert_eq!(server.request_count(), 1);
}

#[test]
fn transport_errors_are_retried_three_times() {
    // Bind then drop a listener to get a loopback port with nothing listening.
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind ephemeral port");
    let addr = listener.local_addr().expect("address");
    drop(listener);
    let url = format!("http://{addr}/hook");
    let sender = WebhookSender::with_config(test_config()).expect("valid config");
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    let event = sample_event(Some(&url), Some("hook-secret"));

    let attempts = sender.deliver(&event, &secrets, &clock, &cancel);
    assert_eq!(attempts.len(), 3);
    for (index, attempt) in attempts.iter().enumerate() {
        assert_eq!(attempt.attempt, index as u32 + 1);
        match &attempt.outcome {
            DeliveryOutcome::TransportError(detail) => {
                assert!(!detail.is_empty());
                assert!(!detail.contains(SECRET));
                assert!(detail.len() <= ochart_alerts::MAX_DELIVERY_DETAIL_LEN);
            }
            other => panic!("expected transport error, got {other:?}"),
        }
    }

    // max_attempts = 1 makes exactly one attempt.
    let single = WebhookSender::with_config(WebhookConfig {
        max_attempts: 1,
        ..test_config()
    })
    .expect("valid config");
    let attempts = single.deliver(&event, &secrets, &clock, &cancel);
    assert_eq!(attempts.len(), 1);
}

#[test]
fn timeout_is_a_transport_failure() {
    let server = TestServer::start(vec![Reply::DelayMs(300, 200)]);
    let sender = WebhookSender::with_config(WebhookConfig {
        timeout_ms: 80,
        max_attempts: 1,
        ..test_config()
    })
    .expect("valid config");
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    let event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));

    let attempts = sender.deliver(&event, &secrets, &clock, &cancel);
    assert_eq!(attempts.len(), 1);
    match &attempts[0].outcome {
        DeliveryOutcome::TransportError(detail) => {
            assert!(detail.contains("timed out"), "{detail}");
        }
        other => panic!("expected timeout transport error, got {other:?}"),
    }
    assert_eq!(server.request_count(), 1);
}

#[test]
fn protocol_errors_are_not_retried_and_details_are_redacted() {
    // A malformed status line echoes the three-character secret back in ochart-net's error
    // message; the alerts sender must redact it before storing the attempt.
    let server = TestServer::start(vec![Reply::Raw("HTTP/1.1 S3C Bad\r\n\r\n")]);
    let sender = WebhookSender::with_config(test_config()).expect("valid config");
    let secrets = secrets_with("S3C");
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    let event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));

    let attempts = sender.deliver(&event, &secrets, &clock, &cancel);
    assert_eq!(attempts.len(), 1, "protocol errors are not retried");
    match &attempts[0].outcome {
        DeliveryOutcome::TransportError(detail) => {
            assert!(!detail.contains("S3C"), "secret leaked in detail: {detail}");
            assert!(detail.contains("[redacted]"), "{detail}");
        }
        other => panic!("expected transport error, got {other:?}"),
    }
    assert_eq!(server.request_count(), 1);
}

#[test]
fn missing_configuration_is_blocked_without_network() {
    let server = TestServer::start(Vec::new());
    let sender = WebhookSender::with_config(test_config()).expect("valid config");
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();

    // No URL on the event: nothing to deliver, no attempts.
    let no_url = sample_event(None, None);
    assert!(
        sender
            .deliver(&no_url, &secrets_with(SECRET), &clock, &cancel)
            .is_empty()
    );

    // URL without a secret id.
    let no_secret_id = sample_event(Some(&server.url("/hook")), None);
    let attempts = sender.deliver(&no_secret_id, &secrets_with(SECRET), &clock, &cancel);
    assert_eq!(
        attempts,
        vec![DeliveryAttempt::new(
            1,
            1_700_000_000_000,
            DeliveryOutcome::Blocked("webhook secret id is missing".to_owned())
        )]
    );

    // Secret id not present in the store.
    let empty_store = MemorySecretStore::new();
    let no_secret = sample_event(Some(&server.url("/hook")), Some("hook-secret"));
    let attempts = sender.deliver(&no_secret, &empty_store, &clock, &cancel);
    assert_eq!(
        attempts,
        vec![DeliveryAttempt::new(
            1,
            1_700_000_000_000,
            DeliveryOutcome::Blocked("webhook secret is not available".to_owned())
        )]
    );

    // Empty secret value is rejected too.
    let attempts = sender.deliver(&no_secret, &secrets_with(""), &clock, &cancel);
    assert_eq!(
        attempts,
        vec![DeliveryAttempt::new(
            1,
            1_700_000_000_000,
            DeliveryOutcome::Blocked("webhook secret is empty".to_owned())
        )]
    );
    assert_eq!(server.request_count(), 0);
}

#[test]
fn ssrf_validation_blocks_local_targets_until_explicitly_allowed() {
    let server = TestServer::start(Vec::new());
    let default_sender = WebhookSender::new();
    assert!(!default_sender.config().allow_local);
    assert_eq!(default_sender.config().timeout_ms, 10_000);
    assert_eq!(default_sender.config().max_attempts, 3);
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();

    // Default secure config blocks loopback before any socket is opened.
    let blocked_event = sample_event(
        Some(&server.url("/hook?token=should-not-appear-in-logs")),
        Some("hook-secret"),
    );
    let attempts = default_sender.deliver(&blocked_event, &secrets, &clock, &cancel);
    assert_eq!(attempts.len(), 1);
    match &attempts[0].outcome {
        DeliveryOutcome::Blocked(reason) => {
            assert!(reason.contains("blocked loopback"), "{reason}");
            assert!(!reason.contains(SECRET));
            assert!(!reason.contains("should-not-appear-in-logs"));
        }
        other => panic!("expected blocked loopback, got {other:?}"),
    }
    thread::sleep(Duration::from_millis(30));
    assert_eq!(server.request_count(), 0);

    // WebSocket scheme is rejected even when local endpoints are allowed.
    let allowed_sender = WebhookSender::with_config(test_config()).expect("valid config");
    let ws_event = sample_event(
        Some(&format!("ws://{}/hook", server.addr)),
        Some("hook-secret"),
    );
    let attempts = allowed_sender.deliver(&ws_event, &secrets, &clock, &cancel);
    assert_eq!(attempts.len(), 1);
    match &attempts[0].outcome {
        DeliveryOutcome::Blocked(reason) => {
            assert!(
                reason.contains("unsupported webhook URL scheme"),
                "{reason}"
            );
        }
        other => panic!("expected unsupported scheme block, got {other:?}"),
    }
    assert_eq!(server.request_count(), 0);

    // Same local URL succeeds once allow_local is explicitly enabled.
    let allowed_event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));
    let attempts = allowed_sender.deliver(&allowed_event, &secrets, &clock, &cancel);
    assert_attempts_success(&attempts, 200);
    assert!(server.wait_for_requests(1, Duration::from_secs(2)));
    assert_eq!(server.request_count(), 1);
}

#[test]
fn retry_delay_schedule_is_exponential_and_capped() {
    let sender = WebhookSender::new();
    assert_eq!(sender.retry_delay_ms(0), 0);
    assert_eq!(sender.retry_delay_ms(1), 500);
    assert_eq!(sender.retry_delay_ms(2), 1_000);
    assert_eq!(sender.retry_delay_ms(3), 2_000);
    assert_eq!(sender.retry_delay_ms(4), 4_000);
    assert_eq!(sender.retry_delay_ms(5), 8_000);
    assert_eq!(sender.retry_delay_ms(6), 8_000);
    assert_eq!(sender.retry_delay_ms(u32::MAX), 8_000);

    let fast = WebhookSender::with_config(WebhookConfig {
        backoff_base_ms: 0,
        ..WebhookConfig::default()
    })
    .expect("zero base backoff is valid");
    assert_eq!(fast.retry_delay_ms(1), 0);
    assert_eq!(fast.retry_delay_ms(2), 0);
}

#[test]
fn webhook_config_bounds_are_enforced() {
    assert!(WebhookConfig::default().validate().is_ok());
    for bad in [
        WebhookConfig {
            max_attempts: 0,
            ..WebhookConfig::default()
        },
        WebhookConfig {
            max_attempts: 4,
            ..WebhookConfig::default()
        },
        WebhookConfig {
            timeout_ms: 0,
            ..WebhookConfig::default()
        },
        WebhookConfig {
            timeout_ms: 60_001,
            ..WebhookConfig::default()
        },
        WebhookConfig {
            max_response_bytes: 0,
            ..WebhookConfig::default()
        },
        WebhookConfig {
            max_response_bytes: 1024 * 1024 + 1,
            ..WebhookConfig::default()
        },
    ] {
        assert!(matches!(
            WebhookSender::with_config(bad),
            Err(ochart_alerts::AlertError::InvalidConfig(_))
        ));
    }
    let custom = WebhookConfig {
        timeout_ms: 10_000,
        max_attempts: 3,
        backoff_base_ms: 250,
        allow_local: false,
        max_response_bytes: 1024,
    };
    let sender = WebhookSender::with_config(custom.clone()).expect("valid custom config");
    assert_eq!(sender.config(), &custom);
}

#[test]
fn cancelling_during_backoff_stops_before_the_next_request() {
    let server = TestServer::start(vec![Reply::Status(503), Reply::Status(200)]);
    let sender = WebhookSender::with_config(WebhookConfig {
        backoff_base_ms: 5_000,
        ..test_config()
    })
    .expect("valid config");
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    let event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));
    let worker = {
        let sender = sender.clone();
        let cancel = cancel.clone();
        thread::spawn(move || sender.deliver(&event, &secrets, &clock, &cancel))
    };
    assert!(server.wait_for_requests(1, Duration::from_secs(2)));
    // Let the client finish reading the 503 response and enter the 5 s backoff.
    thread::sleep(Duration::from_millis(80));
    let started = Instant::now();
    cancel.cancel();
    let attempts = worker.join().expect("delivery worker joins");
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].outcome, DeliveryOutcome::HttpStatus(503));
    assert_eq!(server.request_count(), 1);
}

#[test]
fn pre_cancelled_token_makes_no_request() {
    let server = TestServer::start(Vec::new());
    let sender = WebhookSender::with_config(test_config()).expect("valid config");
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    cancel.cancel();
    let event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));
    let attempts = sender.deliver(&event, &secrets, &clock, &cancel);
    assert!(attempts.is_empty());
    thread::sleep(Duration::from_millis(30));
    assert_eq!(server.request_count(), 0);
}

#[test]
fn public_header_constants_match_the_wire_format() {
    let server = TestServer::start(Vec::new());
    let sender = WebhookSender::with_config(test_config()).expect("valid config");
    let secrets = secrets_with(SECRET);
    let clock = fixed_clock(1_700_000_000_000);
    let cancel = CancelToken::new();
    let event = sample_event(Some(&server.url("/hook")), Some("hook-secret"));
    let attempts = sender.deliver(&event, &secrets, &clock, &cancel);
    assert_attempts_success(&attempts, 200);
    assert!(server.wait_for_requests(1, Duration::from_secs(2)));
    let request = server.requests().remove(0);
    assert!(
        request
            .headers
            .contains_key(&WEBHOOK_TIMESTAMP_HEADER.to_ascii_lowercase())
    );
    assert!(
        request
            .headers
            .contains_key(&WEBHOOK_SIGNATURE_HEADER.to_ascii_lowercase())
    );
    assert_eq!(WEBHOOK_TIMESTAMP_HEADER, "X-OChart-Timestamp");
    assert_eq!(WEBHOOK_SIGNATURE_HEADER, "X-OChart-Signature");
    // SecretStore returns the configured secret unchanged.
    assert_eq!(secrets.get_secret("hook-secret").as_deref(), Some(SECRET));
}
