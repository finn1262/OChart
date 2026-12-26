//! Deterministic RFC 6455 WebSocket client tests against local mock servers (no internet).

mod common;

use std::io::{Read, Write};
use std::thread;
use std::time::{Duration, Instant};

use common::{
    TestServer, accept_ws_handshake, masked_server_frame, read_client_frame, read_http_request,
    server_frame, test_base64, test_sha1, write_all,
};
use ochart_net::{
    CancelToken, NetErrorKind, Url, WsConfig, WsMessage, connect_websocket,
    connect_websocket_with_config,
};

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

fn ws_url(server: &TestServer, path: &str) -> Url {
    Url::parse(&server.url("ws", path)).expect("valid ws url")
}

#[test]
fn handshake_and_text_roundtrip_with_close_handshake() {
    let server = TestServer::start(|mut stream, handle| {
        let Some(handshake) = accept_ws_handshake(&mut stream) else {
            return;
        };
        assert_eq!(handshake.request.line, "GET /ws/btcusdt@kline_1m HTTP/1.1");
        let port = stream.local_addr().expect("local addr").port();
        assert_eq!(
            handshake.request.header("host"),
            Some(format!("127.0.0.1:{port}").as_str())
        );
        assert_eq!(handshake.request.header("upgrade"), Some("websocket"));
        assert_eq!(handshake.request.header("connection"), Some("Upgrade"));
        assert_eq!(
            handshake.request.header("sec-websocket-version"),
            Some("13")
        );
        assert_eq!(handshake.request.header("x-api-key"), Some("demo"));
        assert_eq!(handshake.key.len(), 24);
        assert!(handshake.key.ends_with("=="));

        let frame = read_client_frame(&mut stream).expect("client text frame");
        assert!(frame.fin && frame.masked);
        assert_eq!(frame.rsv, 0);
        assert_eq!(frame.opcode, 1);
        assert_eq!(frame.payload, b"hello server");
        if !write_all(&mut stream, &server_frame(true, 1, b"{\"e\":\"kline\"}")) {
            return;
        }
        let close = read_client_frame(&mut stream).expect("client close frame");
        assert_eq!(close.opcode, 8);
        assert!(close.masked && close.fin);
        assert_eq!(&close.payload[..2], &1000u16.to_be_bytes());
        let _ = write_all(&mut stream, &server_frame(true, 8, &close.payload));
        handle.wait_or_stop(200);
    });

    let cancel = CancelToken::new();
    let headers = vec![("X-Api-Key".to_owned(), "demo".to_owned())];
    let mut ws = connect_websocket(
        &ws_url(&server, "/ws/btcusdt@kline_1m"),
        &headers,
        3000,
        &cancel,
    )
    .expect("connect succeeds");
    assert!(!ws.is_closed());
    ws.send_text("hello server").expect("send text");
    assert_eq!(
        ws.read_message().expect("server text"),
        WsMessage::Text("{\"e\":\"kline\"}".to_owned())
    );
    ws.close().expect("close");
    assert!(ws.is_closed());
    assert_eq!(
        ws.send_text("after close").expect_err("closed").kind(),
        NetErrorKind::Closed
    );
    assert_eq!(
        ws.read_message().expect("server close echo"),
        WsMessage::Close {
            code: Some(1000),
            reason: String::new()
        }
    );
    assert_eq!(
        ws.read_message().expect_err("closed after close").kind(),
        NetErrorKind::Closed
    );
}

#[test]
fn binary_messages_and_extended_payload_lengths() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        let small: Vec<u8> = (0..200u16).map(|i| (i % 251) as u8).collect();
        let large: Vec<u8> = (0..70_000usize).map(|i| (i % 251) as u8).collect();
        if !write_all(&mut stream, &server_frame(true, 2, &small)) {
            return;
        }
        if !write_all(&mut stream, &server_frame(true, 2, &large)) {
            return;
        }
        let frame = read_client_frame(&mut stream).expect("client binary frame");
        assert!(frame.fin && frame.masked);
        assert_eq!(frame.opcode, 2);
        assert_eq!(
            frame.payload,
            (0..300usize).map(|i| (i % 251) as u8).collect::<Vec<u8>>()
        );
        if let Some(close) = read_client_frame(&mut stream) {
            let _ = write_all(&mut stream, &server_frame(true, 8, &close.payload));
        }
        handle.wait_or_stop(100);
    });
    let config = WsConfig::new()
        .with_max_frame_payload_bytes(100_000)
        .with_max_message_bytes(200_000)
        .with_connect_timeout_ms(3000);
    let mut ws =
        connect_websocket_with_config(&ws_url(&server, "/"), &[], &config, &CancelToken::new())
            .expect("connect");
    assert_eq!(
        ws.read_message().expect("200-byte binary"),
        WsMessage::Binary((0..200u16).map(|i| (i % 251) as u8).collect())
    );
    assert_eq!(
        ws.read_message().expect("70k binary"),
        WsMessage::Binary((0..70_000usize).map(|i| (i % 251) as u8).collect())
    );
    let outbound: Vec<u8> = (0..300usize).map(|i| (i % 251) as u8).collect();
    ws.send_binary(&outbound).expect("send binary");
    ws.close().expect("close");
}

#[test]
fn fragmented_text_with_interleaved_ping_utf8_split_and_unsolicited_pong() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        if !write_all(&mut stream, &server_frame(false, 1, b"Hel")) {
            return;
        }
        if !write_all(&mut stream, &server_frame(true, 9, b"ping-1")) {
            return;
        }
        let pong = read_client_frame(&mut stream).expect("automatic pong");
        assert_eq!(pong.opcode, 0xA);
        assert!(pong.masked && pong.fin);
        assert_eq!(pong.payload, b"ping-1");
        if !write_all(&mut stream, &server_frame(false, 0, b"lo ")) {
            return;
        }
        // Split the 3-byte UTF-8 encoding of the euro sign across two continuation frames.
        if !write_all(&mut stream, &server_frame(false, 0, &[0xE2, 0x82])) {
            return;
        }
        if !write_all(&mut stream, &server_frame(true, 0, &[0xAC])) {
            return;
        }
        if !write_all(&mut stream, &server_frame(true, 0xA, b"unsolicited")) {
            return;
        }
        if let Some(close) = read_client_frame(&mut stream) {
            let _ = write_all(&mut stream, &server_frame(true, 8, &close.payload));
        }
        handle.wait_or_stop(100);
    });
    let mut ws =
        connect_websocket(&ws_url(&server, "/"), &[], 3000, &CancelToken::new()).expect("connect");
    assert_eq!(
        ws.read_message().expect("ping"),
        WsMessage::Ping(b"ping-1".to_vec())
    );
    assert_eq!(
        ws.read_message().expect("text"),
        WsMessage::Text("Hello €".to_owned())
    );
    assert_eq!(
        ws.read_message().expect("pong"),
        WsMessage::Pong(b"unsolicited".to_vec())
    );
    ws.close().expect("close");
}

#[test]
fn client_ping_is_answered_and_oversized_control_payload_is_rejected() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        let ping = read_client_frame(&mut stream).expect("client ping");
        assert_eq!(ping.opcode, 9);
        assert!(ping.masked && ping.fin);
        assert_eq!(ping.payload, b"are-you-there");
        if !write_all(&mut stream, &server_frame(true, 0xA, &ping.payload)) {
            return;
        }
        if let Some(close) = read_client_frame(&mut stream) {
            let _ = write_all(&mut stream, &server_frame(true, 8, &close.payload));
        }
        handle.wait_or_stop(100);
    });
    let mut ws =
        connect_websocket(&ws_url(&server, "/"), &[], 3000, &CancelToken::new()).expect("connect");
    assert_eq!(
        ws.send_ping(&[b'x'; 126])
            .expect_err("oversized ping")
            .kind(),
        NetErrorKind::InvalidRequest
    );
    assert_eq!(
        ws.send_pong(&[b'x'; 126])
            .expect_err("oversized pong")
            .kind(),
        NetErrorKind::InvalidRequest
    );
    ws.send_ping(b"are-you-there").expect("ping");
    assert_eq!(
        ws.read_message().expect("pong"),
        WsMessage::Pong(b"are-you-there".to_vec())
    );
    ws.close().expect("close");
}

#[test]
fn server_close_with_code_and_reason_is_echoed_and_reported() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        let mut payload = 1001u16.to_be_bytes().to_vec();
        payload.extend_from_slice(b"going away");
        if !write_all(&mut stream, &server_frame(true, 8, &payload)) {
            return;
        }
        let echo = read_client_frame(&mut stream).expect("client close echo");
        assert_eq!(echo.opcode, 8);
        assert!(echo.masked && echo.fin);
        assert_eq!(echo.payload, 1001u16.to_be_bytes().to_vec());
        handle.wait_or_stop(100);
    });
    let mut ws =
        connect_websocket(&ws_url(&server, "/"), &[], 3000, &CancelToken::new()).expect("connect");
    assert_eq!(
        ws.read_message().expect("close"),
        WsMessage::Close {
            code: Some(1001),
            reason: "going away".to_owned()
        }
    );
    assert!(ws.is_closed());
    assert_eq!(
        ws.read_message().expect_err("already closed").kind(),
        NetErrorKind::Closed
    );
    assert_eq!(
        ws.send_text("x").expect_err("closed").kind(),
        NetErrorKind::Closed
    );
    ws.close().expect("close after peer close is a no-op");
}

#[test]
fn empty_server_close_frame_reports_no_code() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        if !write_all(&mut stream, &server_frame(true, 8, &[])) {
            return;
        }
        let echo = read_client_frame(&mut stream).expect("client close echo");
        assert_eq!(echo.opcode, 8);
        assert!(echo.payload.is_empty());
        handle.wait_or_stop(100);
    });
    let mut ws =
        connect_websocket(&ws_url(&server, "/"), &[], 3000, &CancelToken::new()).expect("connect");
    assert_eq!(
        ws.read_message().expect("close"),
        WsMessage::Close {
            code: None,
            reason: String::new()
        }
    );
}

#[test]
fn client_close_validates_code_and_reason_and_sends_payload() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        let close = read_client_frame(&mut stream).expect("client close");
        assert_eq!(close.opcode, 8);
        let mut expected = 1000u16.to_be_bytes().to_vec();
        expected.extend_from_slice(b"done");
        assert_eq!(close.payload, expected);
        let _ = write_all(&mut stream, &server_frame(true, 8, &close.payload));
        handle.wait_or_stop(100);
    });
    let mut ws =
        connect_websocket(&ws_url(&server, "/"), &[], 3000, &CancelToken::new()).expect("connect");
    assert_eq!(
        ws.close_with(1005, "").expect_err("reserved code").kind(),
        NetErrorKind::InvalidRequest
    );
    assert_eq!(
        ws.close_with(1000, &"x".repeat(124))
            .expect_err("reason too long")
            .kind(),
        NetErrorKind::InvalidRequest
    );
    ws.close_with(1000, "done").expect("close");
    assert_eq!(
        ws.read_message().expect("server echo"),
        WsMessage::Close {
            code: Some(1000),
            reason: "done".to_owned()
        }
    );
    ws.close_with(1000, "again")
        .expect("second close is a no-op");
}

fn expect_protocol_error(frames: Vec<Vec<u8>>) {
    let server = TestServer::start(move |mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        for frame in &frames {
            if !write_all(&mut stream, frame) {
                return;
            }
        }
        let _ = read_client_frame(&mut stream);
        handle.wait_or_stop(100);
    });
    let mut ws =
        connect_websocket(&ws_url(&server, "/"), &[], 3000, &CancelToken::new()).expect("connect");
    let error = ws.read_message().expect_err("protocol error expected");
    assert_eq!(error.kind(), NetErrorKind::Protocol, "{error}");
}

#[test]
fn rejects_malformed_frames() {
    // Masked server frame.
    expect_protocol_error(vec![masked_server_frame(true, 1, b"hi", [1, 2, 3, 4])]);

    // Reserved bits set without a negotiated extension.
    let mut rsv = server_frame(true, 1, b"x");
    rsv[0] |= 0x40;
    expect_protocol_error(vec![rsv]);

    // Unknown opcode 0x3.
    expect_protocol_error(vec![server_frame(true, 3, b"")]);

    // Fragmented control frame (Ping with FIN=0).
    expect_protocol_error(vec![server_frame(false, 9, b"x")]);

    // Control frame payload larger than 125 bytes.
    expect_protocol_error(vec![server_frame(true, 9, &[b'x'; 126])]);

    // Continuation frame without a started fragmented message.
    expect_protocol_error(vec![server_frame(true, 0, b"x")]);

    // New data frame while a fragmented message is in progress.
    expect_protocol_error(vec![
        server_frame(false, 1, b"a"),
        server_frame(true, 1, b"b"),
    ]);

    // Text message with invalid UTF-8.
    expect_protocol_error(vec![server_frame(true, 1, &[0xFF, 0xFE])]);

    // Close frame with a 1-byte payload.
    expect_protocol_error(vec![server_frame(true, 8, &[0x03])]);

    // Close frame with reserved code 1005.
    expect_protocol_error(vec![server_frame(true, 8, &1005u16.to_be_bytes())]);

    // Close frame with invalid UTF-8 reason.
    let mut bad_reason = 1000u16.to_be_bytes().to_vec();
    bad_reason.push(0xFF);
    expect_protocol_error(vec![server_frame(true, 8, &bad_reason)]);

    // 64-bit payload length with the most significant bit set.
    expect_protocol_error(vec![vec![0x81, 127, 0x80, 0, 0, 0, 0, 0, 0, 0]]);
}

#[test]
fn oversize_frame_is_rejected_from_header_alone() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        // Declare a 100-byte text frame while the client cap is 64 bytes; send no payload.
        let _ = write_all(&mut stream, &[0x81, 100]);
        handle.wait_or_stop(600);
    });
    let config = WsConfig::new()
        .with_max_frame_payload_bytes(64)
        .with_max_message_bytes(256)
        .with_connect_timeout_ms(3000);
    let mut ws =
        connect_websocket_with_config(&ws_url(&server, "/"), &[], &config, &CancelToken::new())
            .expect("connect");
    let started = Instant::now();
    let error = ws.read_message().expect_err("frame too large");
    assert_eq!(error.kind(), NetErrorKind::FrameTooLarge, "{error}");
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "must fail from the frame header"
    );
}

#[test]
fn fragmented_message_exceeding_message_cap_is_rejected() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        if !write_all(&mut stream, &server_frame(false, 1, &[b'a'; 60])) {
            return;
        }
        let _ = write_all(&mut stream, &server_frame(true, 0, &[b'b'; 60]));
        handle.wait_or_stop(300);
    });
    let config = WsConfig::new()
        .with_max_frame_payload_bytes(64)
        .with_max_message_bytes(100)
        .with_connect_timeout_ms(3000);
    let mut ws =
        connect_websocket_with_config(&ws_url(&server, "/"), &[], &config, &CancelToken::new())
            .expect("connect");
    let error = ws.read_message().expect_err("message too large");
    assert_eq!(error.kind(), NetErrorKind::FrameTooLarge, "{error}");
}

fn rejected_handshake<F>(build: F, expected_fragment: &str)
where
    F: Fn(&str) -> String + Send + 'static,
{
    let server = TestServer::start(move |mut stream, handle| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        let Some(key) = request.header("sec-websocket-key") else {
            return;
        };
        let accept = test_base64(&test_sha1(format!("{key}{GUID}").as_bytes()));
        let _ = stream.write_all(build(&accept).as_bytes());
        handle.wait_or_stop(300);
    });
    let error = connect_websocket(&ws_url(&server, "/ws"), &[], 2000, &CancelToken::new())
        .expect_err("handshake must be rejected");
    assert_eq!(error.kind(), NetErrorKind::Handshake, "{error}");
    assert!(
        error.message().contains(expected_fragment),
        "expected '{expected_fragment}' in: {error}"
    );
}

#[test]
fn rejects_bad_handshake_responses() {
    rejected_handshake(
        |_| "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n".to_owned(),
        "403",
    );
    rejected_handshake(
        |accept| {
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}x\r\n\r\n"
            )
        },
        "Sec-WebSocket-Accept",
    );
    rejected_handshake(
        |accept| {
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )
        },
        "Upgrade",
    );
    rejected_handshake(
        |accept| {
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )
        },
        "Connection",
    );
    rejected_handshake(
        |accept| {
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: keep-alive\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )
        },
        "Connection",
    );
    rejected_handshake(
        |accept| {
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Extensions: permessage-deflate\r\n\r\n"
            )
        },
        "extension",
    );
    rejected_handshake(
        |accept| {
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: chat\r\n\r\n"
            )
        },
        "subprotocol",
    );
    rejected_handshake(
        |accept| {
            format!(
                "HTTP/1.0 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )
        },
        "HTTP/1.1",
    );
    rejected_handshake(|_| "NOT-HTTP\r\n\r\n".to_owned(), "HTTP version");
    rejected_handshake(|_| "HTTP/1.1 101 Switch".to_owned(), "closed before");
}

#[test]
fn validates_urls_headers_config_and_rejects_plain_http_scheme() {
    let cancel = CancelToken::new();
    let http = Url::parse("http://127.0.0.1:1/").expect("url");
    assert_eq!(
        connect_websocket(&http, &[], 1000, &cancel)
            .expect_err("http rejected")
            .kind(),
        NetErrorKind::Unsupported
    );
    let url = Url::parse("ws://127.0.0.1:1/").expect("url");
    assert_eq!(
        connect_websocket(
            &url,
            &[("Sec-WebSocket-Key".to_owned(), "x".to_owned())],
            1000,
            &cancel
        )
        .expect_err("reserved")
        .kind(),
        NetErrorKind::InvalidRequest
    );
    assert_eq!(
        connect_websocket(
            &url,
            &[("Host".to_owned(), "evil".to_owned())],
            1000,
            &cancel
        )
        .expect_err("reserved host")
        .kind(),
        NetErrorKind::InvalidRequest
    );
    assert_eq!(
        connect_websocket(
            &url,
            &[("X-Test".to_owned(), "a\r\nb".to_owned())],
            1000,
            &cancel
        )
        .expect_err("crlf")
        .kind(),
        NetErrorKind::InvalidRequest
    );
    let config = WsConfig::new().with_max_frame_payload_bytes(0);
    assert_eq!(
        connect_websocket_with_config(&url, &[], &config, &cancel)
            .expect_err("zero cap")
            .kind(),
        NetErrorKind::InvalidRequest
    );
    let config = WsConfig::new().with_max_message_bytes(0);
    assert_eq!(
        connect_websocket_with_config(&url, &[], &config, &cancel)
            .expect_err("zero cap")
            .kind(),
        NetErrorKind::InvalidRequest
    );
}

#[test]
fn wss_to_plaintext_server_fails_with_tls_error() {
    let server = TestServer::start(|mut stream, _| {
        let mut hello = [0u8; 1024];
        let _ = stream.read(&mut hello);
        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
    });
    let url = Url::parse(&server.url("wss", "/ws")).expect("url");
    let error = connect_websocket(&url, &[], 3000, &CancelToken::new()).expect_err("TLS must fail");
    assert_eq!(error.kind(), NetErrorKind::Tls, "{error}");
}

#[test]
fn handshake_times_out_and_honours_pre_cancellation() {
    let server = TestServer::start(|mut stream, handle| {
        if read_http_request(&mut stream).is_some() {
            handle.wait_or_stop(5000);
        }
    });
    let url = ws_url(&server, "/ws");
    let started = Instant::now();
    let error = connect_websocket(&url, &[], 150, &CancelToken::new()).expect_err("timeout");
    assert_eq!(error.kind(), NetErrorKind::Timeout, "{error}");
    assert!(started.elapsed() >= Duration::from_millis(120));
    assert!(started.elapsed() < Duration::from_millis(1500));

    let pre = CancelToken::new();
    pre.cancel();
    let started = Instant::now();
    let error = connect_websocket(&url, &[], 2000, &pre).expect_err("pre-cancelled");
    assert_eq!(error.kind(), NetErrorKind::Cancelled);
    assert!(started.elapsed() < Duration::from_millis(250));
}

#[test]
fn read_message_can_be_cancelled_while_waiting_for_a_frame() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_some() {
            handle.wait_or_stop(5000);
        }
    });
    let cancel = CancelToken::new();
    let mut ws = connect_websocket(&ws_url(&server, "/"), &[], 3000, &cancel).expect("connect");
    let trigger = cancel.clone();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        trigger.cancel();
    });
    let started = Instant::now();
    let error = ws.read_message().expect_err("cancelled");
    canceller.join().expect("canceller thread");
    assert_eq!(error.kind(), NetErrorKind::Cancelled);
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn reads_frame_split_into_single_byte_writes() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        let frame = server_frame(true, 1, b"slow frame");
        for byte in &frame {
            if !write_all(&mut stream, &[*byte]) {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        if let Some(close) = read_client_frame(&mut stream) {
            let _ = write_all(&mut stream, &server_frame(true, 8, &close.payload));
        }
        handle.wait_or_stop(100);
    });
    let mut ws =
        connect_websocket(&ws_url(&server, "/"), &[], 3000, &CancelToken::new()).expect("connect");
    assert_eq!(
        ws.read_message().expect("text"),
        WsMessage::Text("slow frame".to_owned())
    );
    ws.close().expect("close");
}

#[test]
fn reads_frame_delivered_in_same_packet_as_handshake_response() {
    let server = TestServer::start(|mut stream, _| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        let Some(key) = request.header("sec-websocket-key") else {
            return;
        };
        let accept = test_base64(&test_sha1(format!("{key}{GUID}").as_bytes()));
        let mut response = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        )
        .into_bytes();
        response.extend_from_slice(&server_frame(true, 1, b"hello"));
        response.extend_from_slice(&server_frame(true, 8, &1000u16.to_be_bytes()));
        let _ = stream.write_all(&response);
    });
    let mut ws =
        connect_websocket(&ws_url(&server, "/"), &[], 3000, &CancelToken::new()).expect("connect");
    assert_eq!(
        ws.read_message().expect("text"),
        WsMessage::Text("hello".to_owned())
    );
    assert_eq!(
        ws.read_message().expect("close"),
        WsMessage::Close {
            code: Some(1000),
            reason: String::new()
        }
    );
}

#[test]
fn large_text_payload_roundtrips_with_masking() {
    let expected = "abcdefghij".repeat(7000);
    let server_expected = expected.clone();
    let server = TestServer::start(move |mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        let frame = read_client_frame(&mut stream).expect("large client text frame");
        assert!(frame.fin && frame.masked);
        assert_eq!(frame.opcode, 1);
        assert_eq!(frame.payload.len(), 70_000);
        assert_eq!(frame.payload, server_expected.as_bytes());
        if !write_all(&mut stream, &server_frame(true, 1, &frame.payload)) {
            return;
        }
        if let Some(close) = read_client_frame(&mut stream) {
            let _ = write_all(&mut stream, &server_frame(true, 8, &close.payload));
        }
        handle.wait_or_stop(100);
    });
    let mut ws =
        connect_websocket(&ws_url(&server, "/"), &[], 3000, &CancelToken::new()).expect("connect");
    ws.send_text(&expected).expect("send large text");
    assert_eq!(ws.read_message().expect("echo"), WsMessage::Text(expected));
    ws.close().expect("close");
}

#[test]
fn read_message_timeout_reports_idle_then_reads_later_messages() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        if handle.wait_or_stop(180) {
            return;
        }
        if !write_all(&mut stream, &server_frame(true, 1, b"late one")) {
            return;
        }
        if handle.wait_or_stop(60) {
            return;
        }
        if !write_all(&mut stream, &server_frame(true, 1, b"late two")) {
            return;
        }
        if let Some(close) = read_client_frame(&mut stream) {
            let _ = write_all(&mut stream, &server_frame(true, 8, &close.payload));
        }
        handle.wait_or_stop(100);
    });
    let cancel = CancelToken::new();
    let mut ws = connect_websocket(&ws_url(&server, "/"), &[], 3000, &cancel).expect("connect");
    let started = Instant::now();
    assert_eq!(
        ws.read_message_timeout(Duration::from_millis(30))
            .expect("idle timeout is Ok(None), not an error"),
        None
    );
    let idle = started.elapsed();
    assert!(
        idle >= Duration::from_millis(25),
        "waited for the idle timeout: {idle:?}"
    );
    assert!(
        idle < Duration::from_millis(250),
        "idle timeout returned promptly: {idle:?}"
    );
    assert!(!ws.is_closed(), "an idle timeout never closes the socket");
    // Repeated idle polls on the same untouched socket are fine.
    assert_eq!(
        ws.read_message_timeout(Duration::from_millis(20))
            .expect("second idle poll"),
        None
    );
    // The delayed frame arrives later and is read without corruption.
    let mut got = None;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match ws
            .read_message_timeout(Duration::from_millis(40))
            .expect("poll for delayed frame")
        {
            Some(WsMessage::Text(text)) => {
                got = Some(text);
                break;
            }
            Some(other) => panic!("unexpected frame {other:?}"),
            None => {}
        }
    }
    assert_eq!(got.as_deref(), Some("late one"));
    assert_eq!(
        ws.read_message_timeout(Duration::from_millis(1000))
            .expect("second buffered-or-delayed frame"),
        Some(WsMessage::Text("late two".to_owned()))
    );
    // A zero timeout polls without blocking and never consumes partial data.
    assert_eq!(
        ws.read_message_timeout(Duration::ZERO).expect("zero poll"),
        None
    );
    ws.close().expect("close");
    assert_eq!(
        ws.read_message_timeout(Duration::from_millis(1000))
            .expect("server close echo"),
        Some(WsMessage::Close {
            code: Some(1000),
            reason: String::new()
        })
    );
    assert_eq!(
        ws.read_message_timeout(Duration::from_millis(5))
            .expect_err("closed after close")
            .kind(),
        NetErrorKind::Closed
    );
}

#[test]
fn read_message_timeout_does_not_tear_partially_received_frames() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_none() {
            return;
        }
        let frame = server_frame(true, 1, b"trickle");
        for (index, byte) in frame.iter().enumerate() {
            if !write_all(&mut stream, &[*byte]) {
                return;
            }
            let pause = if index == 0 { 2 } else { 14 };
            if handle.wait_or_stop(pause) {
                return;
            }
        }
        if let Some(close) = read_client_frame(&mut stream) {
            let _ = write_all(&mut stream, &server_frame(true, 8, &close.payload));
        }
        handle.wait_or_stop(100);
    });
    let mut ws =
        connect_websocket(&ws_url(&server, "/"), &[], 3000, &CancelToken::new()).expect("connect");
    // The frame takes about 100 ms in total, far longer than the 5 ms timeout, but its first
    // byte arrives immediately: the timeout only bounds the idle wait before a frame starts.
    assert_eq!(
        ws.read_message_timeout(Duration::from_millis(5))
            .expect("partial frame completes"),
        Some(WsMessage::Text("trickle".to_owned()))
    );
    ws.close().expect("close");
}

#[test]
fn read_message_timeout_honours_cancellation_while_idle() {
    let server = TestServer::start(|mut stream, handle| {
        if accept_ws_handshake(&mut stream).is_some() {
            handle.wait_or_stop(5000);
        }
    });
    let cancel = CancelToken::new();
    let mut ws = connect_websocket(&ws_url(&server, "/"), &[], 3000, &cancel).expect("connect");
    let trigger = cancel.clone();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(60));
        trigger.cancel();
    });
    let started = Instant::now();
    let error = ws
        .read_message_timeout(Duration::from_secs(10))
        .expect_err("cancelled while idle");
    canceller.join().expect("canceller thread");
    assert_eq!(error.kind(), NetErrorKind::Cancelled);
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "cancel wakes an idle timeout wait promptly: {:?}",
        started.elapsed()
    );
}
