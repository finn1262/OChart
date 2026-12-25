//! Deterministic HTTP/1.1 client tests against local mock servers (no internet).

mod common;

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::{TestServer, read_http_request, respond, write_all};
use ochart_net::{CancelToken, HttpClient, HttpRequest, NetErrorKind, Url, UrlScheme};

fn get(server: &TestServer, path: &str) -> HttpRequest {
    let url = Url::parse(&server.url("http", path)).expect("valid test url");
    HttpRequest::get(url)
}

fn post(server: &TestServer, path: &str, body: &[u8]) -> HttpRequest {
    let url = Url::parse(&server.url("http", path)).expect("valid test url");
    HttpRequest::post(url, body.to_vec())
}

#[test]
fn get_with_content_length_returns_status_headers_and_body() {
    let server = TestServer::start(|mut stream, _| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        let port = stream.local_addr().expect("local addr").port();
        assert_eq!(request.line, "GET /api/v3/klines?symbol=BTCUSDT HTTP/1.1");
        assert_eq!(
            request.header("host"),
            Some(format!("127.0.0.1:{port}").as_str())
        );
        assert_eq!(request.header("user-agent"), Some("OChart/0.0"));
        assert_eq!(request.header("accept"), Some("*/*"));
        assert_eq!(request.header("connection"), Some("keep-alive"));
        assert_eq!(request.header("x-custom"), Some("value"));
        respond(
            &mut stream,
            "200 OK",
            &[
                ("Content-Type", "text/plain"),
                ("X-Multi", "a"),
                ("X-Multi", "b"),
            ],
            b"hello",
        );
    });
    let client = HttpClient::new();
    let request = get(&server, "/api/v3/klines?symbol=BTCUSDT").with_header("X-Custom", "value");
    let response = client
        .send(&request, &CancelToken::new())
        .expect("GET succeeds");
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("text/plain"));
    assert_eq!(response.header("X-MULTI"), Some("a"));
    assert_eq!(response.header("x-missing"), None);
    assert_eq!(response.body, b"hello");
    assert_eq!(response.text().expect("utf8"), "hello");
}

#[test]
fn post_sends_body_with_content_length() {
    let server = TestServer::start(|mut stream, _| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/submit");
        assert_eq!(request.header("content-length"), Some("7"));
        assert_eq!(request.body, b"a=1&b=2");
        respond(
            &mut stream,
            "201 Created",
            &[("Content-Type", "application/json")],
            b"{\"ok\":true}",
        );
    });
    let client = HttpClient::new();
    let response = client
        .send(&post(&server, "/submit", b"a=1&b=2"), &CancelToken::new())
        .expect("POST succeeds");
    assert_eq!(response.status, 201);
    assert_eq!(response.text().expect("utf8"), "{\"ok\":true}");
}

#[test]
fn reads_chunked_body_with_extensions_and_trailers_across_writes() {
    let server = TestServer::start(|mut stream, _| {
        if read_http_request(&mut stream).is_none() {
            return;
        }
        let pieces: &[&[u8]] = &[
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/plain\r\n\r\n",
            b"5;ext=1\r\n",
            b"hello",
            b"\r\n",
            b"6\r\n world\r\n",
            b"0\r\n",
            b"X-Trailer: yes\r\n",
            b"\r\n",
        ];
        for piece in pieces {
            if !write_all(&mut stream, piece) {
                return;
            }
            thread::sleep(Duration::from_millis(2));
        }
    });
    let client = HttpClient::new();
    let response = client
        .send(&get(&server, "/chunked"), &CancelToken::new())
        .expect("chunked");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hello world");
    assert_eq!(response.text().expect("utf8"), "hello world");
}

#[test]
fn reuses_keep_alive_connection_for_sequential_requests() {
    let connections = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&connections);
    let server = TestServer::start(move |mut stream, _| {
        counter.fetch_add(1, Ordering::SeqCst);
        let mut served = 0;
        while let Some(request) = read_http_request(&mut stream) {
            let body = format!("resp{}", request.target);
            if !respond(&mut stream, "200 OK", &[], body.as_bytes()) {
                return;
            }
            served += 1;
            if served >= 2 {
                return;
            }
        }
    });
    let client = HttpClient::new();
    let first = client
        .send(&get(&server, "/one"), &CancelToken::new())
        .expect("first");
    let second = client
        .send(&get(&server, "/two"), &CancelToken::new())
        .expect("second");
    assert_eq!(first.body, b"resp/one");
    assert_eq!(second.body, b"resp/two");
    assert_eq!(
        connections.load(Ordering::SeqCst),
        1,
        "second request must reuse the pooled connection"
    );
    client.clear_idle();
}

#[test]
fn stale_pooled_connection_is_retried_once_on_a_fresh_connection() {
    let connections = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&connections);
    let server = TestServer::start(move |mut stream, handle| {
        counter.fetch_add(1, Ordering::SeqCst);
        let Some(_request) = read_http_request(&mut stream) else {
            return;
        };
        let body: &[u8] = if handle.index == 0 { b"one" } else { b"two" };
        // Claim keep-alive but close the socket right after responding, simulating an idle timeout.
        respond(&mut stream, "200 OK", &[("Connection", "keep-alive")], body);
    });
    let client = HttpClient::new();
    let first = client
        .send(&get(&server, "/one"), &CancelToken::new())
        .expect("first");
    assert_eq!(first.body, b"one");
    thread::sleep(Duration::from_millis(30));
    let second = client
        .send(&get(&server, "/two"), &CancelToken::new())
        .expect("second retries fresh");
    assert_eq!(second.body, b"two");
    assert_eq!(connections.load(Ordering::SeqCst), 2);
}

#[test]
fn follows_relative_and_absolute_redirects_and_enforces_limit() {
    let server = TestServer::start(|mut stream, _| {
        while let Some(request) = read_http_request(&mut stream) {
            let port = stream.local_addr().expect("local addr").port();
            match request.target.as_str() {
                "/start" => {
                    respond(
                        &mut stream,
                        "302 Found",
                        &[("Location", "/next"), ("Connection", "close")],
                        b"",
                    );
                }
                "/next" => {
                    let location = format!("http://127.0.0.1:{port}/final");
                    respond(
                        &mut stream,
                        "301 Moved Permanently",
                        &[("Location", &location), ("Connection", "close")],
                        b"",
                    );
                }
                "/final" => {
                    respond(&mut stream, "200 OK", &[("Connection", "close")], b"done");
                }
                _ => {
                    respond(
                        &mut stream,
                        "404 Not Found",
                        &[("Connection", "close")],
                        b"",
                    );
                }
            }
        }
    });
    let client = HttpClient::new();
    let response = client
        .send(&get(&server, "/start"), &CancelToken::new())
        .expect("redirects");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"done");

    let error = client
        .send(
            &get(&server, "/start").with_max_redirects(0),
            &CancelToken::new(),
        )
        .expect_err("zero redirects allowed");
    assert_eq!(error.kind(), NetErrorKind::RedirectLimit);

    let error = client
        .send(
            &get(&server, "/start").with_max_redirects(1),
            &CancelToken::new(),
        )
        .expect_err("two redirects exceed limit 1");
    assert_eq!(error.kind(), NetErrorKind::RedirectLimit);
}

#[test]
fn redirect_status_controls_method_and_body() {
    let server = TestServer::start(|mut stream, _| {
        while let Some(request) = read_http_request(&mut stream) {
            match request.target.as_str() {
                "/r303" => {
                    respond(
                        &mut stream,
                        "303 See Other",
                        &[("Location", "/echo"), ("Connection", "close")],
                        b"",
                    );
                }
                "/r302" => {
                    respond(
                        &mut stream,
                        "302 Found",
                        &[("Location", "/echo"), ("Connection", "close")],
                        b"",
                    );
                }
                "/r307" => {
                    respond(
                        &mut stream,
                        "307 Temporary Redirect",
                        &[("Location", "/echo"), ("Connection", "close")],
                        b"",
                    );
                }
                "/echo" => {
                    let body = format!(
                        "{}:{}",
                        request.method,
                        String::from_utf8_lossy(&request.body)
                    );
                    respond(
                        &mut stream,
                        "200 OK",
                        &[("Connection", "close")],
                        body.as_bytes(),
                    );
                }
                _ => {
                    respond(
                        &mut stream,
                        "404 Not Found",
                        &[("Connection", "close")],
                        b"",
                    );
                }
            }
        }
    });
    let client = HttpClient::new();
    for (path, expected) in [
        ("/r303", "GET:"),
        ("/r302", "GET:"),
        ("/r307", "POST:payload"),
    ] {
        let response = client
            .send(&post(&server, path, b"payload"), &CancelToken::new())
            .expect("send");
        assert_eq!(response.text().expect("utf8"), expected, "{path}");
    }
}

#[test]
fn redirects_strip_sensitive_headers_only_on_origin_change() {
    let target = TestServer::start(|mut stream, _| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        let body = format!(
            "auth={} cookie={} custom={}",
            request.header("authorization").unwrap_or("none"),
            request.header("cookie").unwrap_or("none"),
            request.header("x-custom").unwrap_or("none")
        );
        respond(
            &mut stream,
            "200 OK",
            &[("Connection", "close")],
            body.as_bytes(),
        );
    });
    let target_url = target.url("http", "/target");
    let redirector = TestServer::start(move |mut stream, _| {
        while let Some(request) = read_http_request(&mut stream) {
            match request.target.as_str() {
                "/same" => {
                    respond(
                        &mut stream,
                        "302 Found",
                        &[("Location", "/echo"), ("Connection", "close")],
                        b"",
                    );
                }
                "/cross" => {
                    respond(
                        &mut stream,
                        "302 Found",
                        &[("Location", &target_url), ("Connection", "close")],
                        b"",
                    );
                }
                "/echo" => {
                    let body = format!(
                        "auth={} cookie={} custom={}",
                        request.header("authorization").unwrap_or("none"),
                        request.header("cookie").unwrap_or("none"),
                        request.header("x-custom").unwrap_or("none")
                    );
                    respond(
                        &mut stream,
                        "200 OK",
                        &[("Connection", "close")],
                        body.as_bytes(),
                    );
                }
                _ => {
                    respond(
                        &mut stream,
                        "404 Not Found",
                        &[("Connection", "close")],
                        b"",
                    );
                }
            }
        }
    });
    let client = HttpClient::new();
    let with_secrets = |request: HttpRequest| {
        request
            .with_header("Authorization", "Bearer secret")
            .with_header("Cookie", "sid=1")
            .with_header("X-Custom", "keep")
    };

    let same = client
        .send(
            &with_secrets(get(&redirector, "/same")),
            &CancelToken::new(),
        )
        .expect("same-origin redirect");
    assert_eq!(
        same.text().expect("utf8"),
        "auth=Bearer secret cookie=sid=1 custom=keep"
    );

    let cross = client
        .send(
            &with_secrets(get(&redirector, "/cross")),
            &CancelToken::new(),
        )
        .expect("cross-origin redirect");
    assert_eq!(
        cross.text().expect("utf8"),
        "auth=none cookie=none custom=keep"
    );
}

#[test]
fn redirect_without_location_is_returned_and_non_http_redirect_is_rejected() {
    let server = TestServer::start(|mut stream, _| {
        while let Some(request) = read_http_request(&mut stream) {
            match request.target.as_str() {
                "/noloc" => {
                    respond(
                        &mut stream,
                        "302 Found",
                        &[("Connection", "close")],
                        b"no location",
                    );
                }
                "/ws" => {
                    respond(
                        &mut stream,
                        "302 Found",
                        &[("Location", "ws://127.0.0.1:9/ws"), ("Connection", "close")],
                        b"",
                    );
                }
                _ => {
                    respond(
                        &mut stream,
                        "404 Not Found",
                        &[("Connection", "close")],
                        b"",
                    );
                }
            }
        }
    });
    let client = HttpClient::new();
    let response = client
        .send(&get(&server, "/noloc"), &CancelToken::new())
        .expect("passthrough");
    assert_eq!(response.status, 302);
    assert_eq!(response.body, b"no location");
    let error = client
        .send(&get(&server, "/ws"), &CancelToken::new())
        .expect_err("ws redirect rejected");
    assert_eq!(error.kind(), NetErrorKind::Unsupported);
}

#[test]
fn rejects_oversize_content_length_and_chunked_bodies() {
    let server = TestServer::start(|mut stream, handle| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        match request.target.as_str() {
            "/cl" => {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n");
                handle.wait_or_stop(300);
            }
            "/chunked" => {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n");
                let _ = stream.write_all(b"40\r\n");
                let _ = stream.write_all(&[b'a'; 0x40]);
                let _ = stream.write_all(b"\r\n0\r\n\r\n");
                handle.wait_or_stop(300);
            }
            _ => {
                respond(
                    &mut stream,
                    "404 Not Found",
                    &[("Connection", "close")],
                    b"",
                );
            }
        }
    });
    let client = HttpClient::new();
    let error = client
        .send(
            &get(&server, "/cl").with_max_response_bytes(100),
            &CancelToken::new(),
        )
        .expect_err("content-length over cap");
    assert_eq!(error.kind(), NetErrorKind::ResponseTooLarge);
    let error = client
        .send(
            &get(&server, "/chunked").with_max_response_bytes(32),
            &CancelToken::new(),
        )
        .expect_err("chunked over cap");
    assert_eq!(error.kind(), NetErrorKind::ResponseTooLarge);
}

#[test]
fn reads_close_delimited_http10_and_empty_bodies() {
    let server = TestServer::start(|mut stream, _| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        match request.target.as_str() {
            "/http10" => {
                let _ = stream
                    .write_all(b"HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\n\r\nold-school");
            }
            "/close" => {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nuntil-eof");
            }
            "/empty" => {
                let _ = stream.write_all(
                    b"HTTP/1.1 204 No Content\r\nContent-Length: 10\r\nConnection: close\r\n\r\n",
                );
            }
            _ => {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        }
    });
    let client = HttpClient::new();
    let response = client
        .send(&get(&server, "/http10"), &CancelToken::new())
        .expect("http/1.0");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"old-school");
    assert_eq!(response.header("content-type"), Some("text/plain"));

    let response = client
        .send(&get(&server, "/close"), &CancelToken::new())
        .expect("close-delimited");
    assert_eq!(response.body, b"until-eof");

    let response = client
        .send(&get(&server, "/empty"), &CancelToken::new())
        .expect("204");
    assert_eq!(response.status, 204);
    assert!(response.body.is_empty());
}

#[test]
fn malformed_responses_map_to_protocol_errors_and_statuses_pass_through() {
    struct Case {
        path: &'static str,
        raw: Vec<u8>,
        expected: Result<(u16, &'static [u8]), NetErrorKind>,
        bad_text: bool,
    }
    let cases = vec![
        Case { path: "/badstatus", raw: b"HTTP/9.9 200 OK\r\n\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/badcode", raw: b"HTTP/1.1 2x0 OK\r\n\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/code600", raw: b"HTTP/1.1 600 Too Big\r\nContent-Length: 0\r\n\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/nocolon", raw: b"HTTP/1.1 200 OK\r\nBrokenHeader\r\n\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/badheader", raw: b"HTTP/1.1 200 OK\r\nBad Name: x\r\n\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/conflict-cl", raw: b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/bad-cl", raw: b"HTTP/1.1 200 OK\r\nContent-Length: -1\r\n\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/both-framing", raw: b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 4\r\n\r\n0\r\n\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/gzip-te", raw: b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/truncated-cl", raw: b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/bad-chunk-size", raw: b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/bad-chunk-crlf", raw: b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabcXX0\r\n\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/eof-headers", raw: b"HTTP/1.1 200 OK\r\nContent-Len".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/switch101", raw: b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n".to_vec(), expected: Err(NetErrorKind::Protocol), bad_text: false },
        Case { path: "/non-utf8", raw: b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n\xFF".to_vec(), expected: Ok((200, &[0xFF])), bad_text: true },
        Case { path: "/100-then-200", raw: b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec(), expected: Ok((200, b"ok")), bad_text: false },
        Case { path: "/404", raw: b"HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\n\r\nnope".to_vec(), expected: Ok((404, b"nope")), bad_text: false },
        Case { path: "/599", raw: b"HTTP/1.1 599 Weird\r\nContent-Length: 0\r\n\r\n".to_vec(), expected: Ok((599, b"")), bad_text: false },
    ];
    let mut responses = Vec::new();
    for case in &cases {
        responses.push((case.path, case.raw.clone()));
    }
    let server = TestServer::start(move |mut stream, _| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        if let Some((_, raw)) = responses.iter().find(|(path, _)| *path == request.target) {
            let _ = stream.write_all(raw);
        }
    });

    let client = HttpClient::new();
    for case in &cases {
        let request = get(&server, case.path).with_timeout_ms(3000);
        let result = client.send(&request, &CancelToken::new());
        match &case.expected {
            Ok((status, body)) => {
                let response = result
                    .unwrap_or_else(|error| panic!("{}: unexpected error {error}", case.path));
                assert_eq!(response.status, *status, "{}", case.path);
                assert_eq!(response.body, *body, "{}", case.path);
                if case.bad_text {
                    assert_eq!(
                        response.text().expect_err("invalid utf8").kind(),
                        NetErrorKind::Protocol
                    );
                }
            }
            Err(kind) => {
                let error = result.expect_err("expected protocol failure");
                assert_eq!(error.kind(), *kind, "{}: {error}", case.path);
            }
        }
    }
}

#[test]
fn rejects_oversized_response_headers() {
    let server = TestServer::start(|mut stream, _| {
        if read_http_request(&mut stream).is_none() {
            return;
        }
        let mut raw = b"HTTP/1.1 200 OK\r\nX-Big: ".to_vec();
        raw.extend(std::iter::repeat_n(b'a', 70_000));
        raw.extend_from_slice(b"\r\n\r\n");
        let _ = stream.write_all(&raw);
    });
    let client = HttpClient::new();
    let error = client
        .send(&get(&server, "/big"), &CancelToken::new())
        .expect_err("headers too big");
    assert_eq!(error.kind(), NetErrorKind::Protocol);
}

#[test]
fn times_out_when_server_stalls() {
    let server = TestServer::start(|mut stream, handle| {
        if read_http_request(&mut stream).is_some() {
            handle.wait_or_stop(5000);
        }
    });
    let client = HttpClient::new();
    let started = Instant::now();
    let error = client
        .send(
            &get(&server, "/slow").with_timeout_ms(150),
            &CancelToken::new(),
        )
        .expect_err("times out");
    let elapsed = started.elapsed();
    assert_eq!(error.kind(), NetErrorKind::Timeout);
    assert!(elapsed >= Duration::from_millis(120), "{elapsed:?}");
    assert!(elapsed < Duration::from_millis(2000), "{elapsed:?}");
}

#[test]
fn cancellation_is_immediate_and_interrupts_a_stalled_request() {
    let server = TestServer::start(|mut stream, handle| {
        if read_http_request(&mut stream).is_some() {
            handle.wait_or_stop(5000);
        }
    });
    let client = HttpClient::new();

    let pre_cancelled = CancelToken::new();
    pre_cancelled.cancel();
    let started = Instant::now();
    let error = client
        .send(&get(&server, "/x"), &pre_cancelled)
        .expect_err("pre-cancelled");
    assert_eq!(error.kind(), NetErrorKind::Cancelled);
    assert!(started.elapsed() < Duration::from_millis(250));

    let token = CancelToken::new();
    let trigger = token.clone();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        trigger.cancel();
    });
    let started = Instant::now();
    let error = client
        .send(&get(&server, "/slow").with_timeout_ms(10_000), &token)
        .expect_err("cancelled mid-flight");
    canceller.join().expect("canceller thread");
    assert_eq!(error.kind(), NetErrorKind::Cancelled);
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn rejects_invalid_requests_before_touching_the_network() {
    let client = HttpClient::new();
    let url = Url::parse("http://127.0.0.1:1/").expect("url");
    let request = HttpRequest::get(url.clone()).with_header("X-Bad", "a\r\nInjected: 1");
    assert_eq!(
        client
            .send(&request, &CancelToken::new())
            .expect_err("crlf")
            .kind(),
        NetErrorKind::InvalidRequest
    );
    let request = HttpRequest::get(url.clone()).with_header("Bad Name", "x");
    assert_eq!(
        client
            .send(&request, &CancelToken::new())
            .expect_err("bad name")
            .kind(),
        NetErrorKind::InvalidRequest
    );
    let request = HttpRequest::get(url.clone()).with_header("Host", "example.com");
    assert_eq!(
        client
            .send(&request, &CancelToken::new())
            .expect_err("managed")
            .kind(),
        NetErrorKind::InvalidRequest
    );
    let ws = Url::parse("ws://127.0.0.1:1/").expect("url");
    assert_eq!(
        client
            .send(&HttpRequest::get(ws), &CancelToken::new())
            .expect_err("ws scheme")
            .kind(),
        NetErrorKind::Unsupported
    );
    let bad_path = Url {
        scheme: UrlScheme::Http,
        host: "127.0.0.1".to_owned(),
        port: 1,
        path: "nofslash".to_owned(),
    };
    assert_eq!(
        client
            .send(&HttpRequest::get(bad_path), &CancelToken::new())
            .expect_err("bad path")
            .kind(),
        NetErrorKind::InvalidUrl
    );
    assert_eq!(
        HttpRequest::get(url).with_timeout_ms(1234).timeout_ms(),
        1234
    );
}

#[test]
fn https_to_plaintext_server_fails_with_tls_error() {
    let server = TestServer::start(|mut stream, _| {
        let mut hello = [0u8; 1024];
        let _ = stream.read(&mut hello);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nno");
    });
    let client = HttpClient::new();
    let url = Url::parse(&server.url("https", "/")).expect("url");
    let request = HttpRequest::get(url).with_timeout_ms(5000);
    let error = client
        .send(&request, &CancelToken::new())
        .expect_err("TLS must fail");
    assert_eq!(error.kind(), NetErrorKind::Tls, "{error}");
}

#[test]
fn clear_idle_forces_a_new_connection() {
    let connections = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&connections);
    let server = TestServer::start(move |mut stream, _| {
        counter.fetch_add(1, Ordering::SeqCst);
        let Some(_request) = read_http_request(&mut stream) else {
            return;
        };
        respond(&mut stream, "200 OK", &[], b"ok");
        // keep the connection open briefly so the client can pool it
        thread::sleep(Duration::from_millis(100));
    });
    let client = HttpClient::new();
    let first = client
        .send(&get(&server, "/a"), &CancelToken::new())
        .expect("first");
    assert_eq!(first.body, b"ok");
    client.clear_idle();
    let second = client
        .send(&get(&server, "/b"), &CancelToken::new())
        .expect("second");
    assert_eq!(second.body, b"ok");
    assert_eq!(connections.load(Ordering::SeqCst), 2);
}
