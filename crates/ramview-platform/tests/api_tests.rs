use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ramview_core::models::{MemorySnapshot, ProcessMemoryInfo, SystemMemoryVisualState};
use ramview_platform::api_server::{
    new_snapshot_cache, publish_snapshot, ApiPolicy, LocalApiServer, SharedSnapshot, SnapshotCache,
};
use ramview_platform::icon_extractor::IconExtractor;
use ramview_platform::process_monitor::ProcessMonitor;
use ramview_platform::ram_monitor::RAMMonitor;
use ramview_platform::terminator::ProcessTerminator;

fn start_with_cache(policy: ApiPolicy, cache: SnapshotCache) -> LocalApiServer {
    LocalApiServer::start_on_port(
        Arc::new(RAMMonitor::new()),
        Arc::new(ProcessMonitor::new(IconExtractor::new())),
        Arc::new(ProcessTerminator::new()),
        cache,
        0,
        Arc::new(Mutex::new(policy)),
    )
}

fn start(policy: ApiPolicy) -> LocalApiServer {
    start_with_cache(policy, new_snapshot_cache())
}

fn send(port: u16, raw: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to local API");
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    stream.write_all(raw.as_bytes()).unwrap();
    let mut response = Vec::new();
    let _ = stream.read_to_end(&mut response);
    String::from_utf8_lossy(&response).to_string()
}

fn get(port: u16, path: &str) -> String {
    send(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
    )
}

fn post(port: u16, path: &str, headers: &str, body: &str) -> String {
    send(
        port,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{headers}Connection: close\r\n\r\n{body}",
            body.len()
        ),
    )
}

fn status(response: &str) -> &str {
    response.lines().next().unwrap_or("")
}

fn header<'a>(response: &'a str, name: &str) -> Option<&'a str> {
    response.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.eq_ignore_ascii_case(name) {
            Some(value.trim())
        } else {
            None
        }
    })
}

fn body(response: &str) -> &str {
    response.split("\r\n\r\n").nth(1).unwrap_or("")
}

#[test]
fn health_reports_the_actual_bound_port() {
    let server = start(ApiPolicy::default());
    let port = server.port();
    assert_ne!(port, 0);
    assert!(!server.bound_addresses().is_empty());

    let response = get(port, "/api/health");
    assert!(status(&response).starts_with("HTTP/1.1 200"), "{response}");
    assert_eq!(header(&response, "Access-Control-Allow-Origin"), Some("*"));
    assert!(body(&response).contains(&format!("\"port\":{port}")));
}

#[test]
fn rejects_foreign_or_missing_host_headers() {
    let server = start(ApiPolicy::default());
    let port = server.port();

    let foreign = send(
        port,
        &format!(
            "GET /api/snapshot HTTP/1.1\r\nHost: evil.example:{port}\r\nConnection: close\r\n\r\n"
        ),
    );
    assert!(status(&foreign).starts_with("HTTP/1.1 403"), "{foreign}");

    let missing = send(
        port,
        "GET /api/snapshot HTTP/1.1\r\nConnection: close\r\n\r\n",
    );
    assert!(status(&missing).starts_with("HTTP/1.1 403"), "{missing}");

    // localhost and [::1] hosts are accepted.
    let localhost = send(
        port,
        &format!("GET /api/health HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"),
    );
    assert!(
        status(&localhost).starts_with("HTTP/1.1 200"),
        "{localhost}"
    );
    let ipv6 = send(
        port,
        &format!("GET /api/health HTTP/1.1\r\nHost: [::1]:{port}\r\nConnection: close\r\n\r\n"),
    );
    assert!(status(&ipv6).starts_with("HTTP/1.1 200"), "{ipv6}");
}

#[test]
fn rejects_unsupported_methods_with_405() {
    let server = start(ApiPolicy::default());
    let port = server.port();

    let response = post(port, "/api/health", "", "");
    assert!(status(&response).starts_with("HTTP/1.1 405"), "{response}");
    assert_eq!(header(&response, "Allow"), Some("GET, OPTIONS"));

    let response = post(port, "/api/snapshot", "", "");
    assert!(status(&response).starts_with("HTTP/1.1 405"), "{response}");

    let response = get(port, "/api/kill");
    assert!(status(&response).starts_with("HTTP/1.1 405"), "{response}");
    assert_eq!(header(&response, "Allow"), Some("POST, OPTIONS"));
    assert_eq!(header(&response, "Access-Control-Allow-Origin"), None);

    let response = get(port, "/api/unknown");
    assert!(status(&response).starts_with("HTTP/1.1 404"), "{response}");
}

#[test]
fn options_preflight_keeps_cors_for_read_endpoints_only() {
    let server = start(ApiPolicy::default());
    let port = server.port();

    let snapshot = send(
        port,
        &format!(
            "OPTIONS /api/snapshot HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        ),
    );
    assert!(status(&snapshot).starts_with("HTTP/1.1 204"), "{snapshot}");
    assert_eq!(header(&snapshot, "Access-Control-Allow-Origin"), Some("*"));

    let kill = send(
        port,
        &format!(
            "OPTIONS /api/kill HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        ),
    );
    assert!(status(&kill).starts_with("HTTP/1.1 204"), "{kill}");
    assert_eq!(header(&kill, "Access-Control-Allow-Origin"), None);
}

#[test]
fn snapshot_returns_process_payload_with_cors() {
    let server = start(ApiPolicy::default());
    let port = server.port();

    let response = get(port, "/api/snapshot");
    assert!(status(&response).starts_with("HTTP/1.1 200"), "{response}");
    assert_eq!(header(&response, "Access-Control-Allow-Origin"), Some("*"));
    assert!(header(&response, "ETag").is_some());
    let payload: serde_json::Value = serde_json::from_str(body(&response)).unwrap();
    assert!(payload["totalPhysicalBytes"].as_u64().unwrap() > 0);
    let processes = payload["processes"].as_array().unwrap();
    if let Some(first) = processes.first() {
        assert!(first["privateBytes"].is_i64() || first["privateBytes"].is_u64());
    }
    assert!(payload["history"].is_array());
}

#[test]
fn snapshot_serves_the_published_cache_and_supports_etag_and_icons_flag() {
    let cache = new_snapshot_cache();
    let mut process = ProcessMemoryInfo::new(4242, "cachedproc", 64 * 1024 * 1024);
    process.icon_png_bytes = Some(Arc::from(&[1u8, 2, 3, 4][..]));
    process.percentage_of_tracked = 50.0;
    let snapshot = MemorySnapshot::new(
        8 * 1024 * 1024 * 1024,
        4 * 1024 * 1024 * 1024,
        4 * 1024 * 1024 * 1024,
    );
    let timestamp = snapshot.timestamp;
    publish_snapshot(
        &cache,
        Arc::new(SharedSnapshot::new(
            snapshot,
            vec![process],
            SystemMemoryVisualState::Normal,
        )),
    );
    let server = start_with_cache(ApiPolicy::default(), cache);
    let port = server.port();

    let response = get(port, "/api/snapshot");
    assert!(status(&response).starts_with("HTTP/1.1 200"), "{response}");
    let etag = header(&response, "ETag").expect("ETag header").to_string();
    assert_eq!(etag, format!("\"{}\"", timestamp.timestamp_millis()));
    let payload: serde_json::Value = serde_json::from_str(body(&response)).unwrap();
    assert_eq!(payload["processes"][0]["processName"], "cachedproc");
    assert_eq!(payload["processes"][0]["iconPngBytes"], "AQIDBA==");

    // Same ETag -> 304 without a body.
    let not_modified = send(
        port,
        &format!(
            "GET /api/snapshot HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nIf-None-Match: {etag}\r\nConnection: close\r\n\r\n"
        ),
    );
    assert!(
        status(&not_modified).starts_with("HTTP/1.1 304"),
        "{not_modified}"
    );
    assert_eq!(body(&not_modified), "");

    // icons=0 skips the base64 icon entirely.
    let without_icons = get(port, "/api/snapshot?icons=0");
    let payload: serde_json::Value = serde_json::from_str(body(&without_icons)).unwrap();
    assert!(payload["processes"][0]["iconPngBytes"].is_null());
}

#[test]
fn kill_is_disabled_by_default() {
    let server = start(ApiPolicy::default());
    let port = server.port();

    let response = post(port, "/api/kill", "", r#"{"pid":4}"#);
    assert!(status(&response).starts_with("HTTP/1.1 403"), "{response}");
    assert_eq!(header(&response, "Access-Control-Allow-Origin"), None);
    assert!(body(&response).contains("disabled"));
}

#[test]
fn kill_requires_matching_token_when_enabled() {
    let server = start(ApiPolicy {
        enabled: true,
        allow_remote_kill: true,
        token: "secret-token".to_string(),
    });
    let port = server.port();

    let missing = post(port, "/api/kill", "", r#"{"pid":4}"#);
    assert!(status(&missing).starts_with("HTTP/1.1 403"), "{missing}");
    assert_eq!(header(&missing, "Access-Control-Allow-Origin"), None);

    let wrong = post(
        port,
        "/api/kill",
        "X-RamView-Token: nope\r\n",
        r#"{"pid":4}"#,
    );
    assert!(status(&wrong).starts_with("HTTP/1.1 403"), "{wrong}");

    // Correct token still refuses protected processes (PID 4 = System).
    let protected = post(
        port,
        "/api/kill",
        "X-RamView-Token: secret-token\r\n",
        r#"{"pid":4}"#,
    );
    assert!(
        status(&protected).starts_with("HTTP/1.1 403"),
        "{protected}"
    );
    assert!(body(&protected).contains("protected"), "{protected}");
}

#[test]
fn kill_rejects_malformed_json_and_missing_pid() {
    let server = start(ApiPolicy {
        enabled: true,
        allow_remote_kill: true,
        token: "secret-token".to_string(),
    });
    let port = server.port();

    let invalid = post(
        port,
        "/api/kill",
        "X-RamView-Token: secret-token\r\n",
        "{oops",
    );
    assert!(status(&invalid).starts_with("HTTP/1.1 400"), "{invalid}");

    let missing = post(port, "/api/kill", "X-RamView-Token: secret-token\r\n", "{}");
    assert!(status(&missing).starts_with("HTTP/1.1 400"), "{missing}");
}

#[test]
fn oversized_body_is_rejected_with_413() {
    let server = start(ApiPolicy::default());
    let port = server.port();

    // Declared Content-Length above the 64 KB cap is rejected before reading the body.
    let response = send(
        port,
        &format!(
            "POST /api/kill HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 70000\r\nConnection: close\r\n\r\n"
        ),
    );
    assert!(status(&response).starts_with("HTTP/1.1 413"), "{response}");

    // A full 1 MB body over the wire is also rejected.
    let big = "x".repeat(1024 * 1024);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let head = format!(
        "POST /api/kill HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        big.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(big.as_bytes());
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    assert!(status(&response).starts_with("HTTP/1.1 413"), "{response}");
}

#[test]
fn disabled_api_does_not_bind_any_port() {
    let server = start(ApiPolicy {
        enabled: false,
        ..ApiPolicy::default()
    });
    assert!(server.bound_addresses().is_empty());
}

#[test]
fn concurrent_connections_over_the_cap_get_503() {
    let server = start(ApiPolicy::default());
    let port = server.port();

    // Hold 16 idle connections open so the server's accept loop hits MAX_CONNECTIONS.
    let mut idle = Vec::new();
    for _ in 0..16 {
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        idle.push(stream);
    }

    let mut last = String::new();
    for _ in 0..50 {
        let response = get(port, "/api/health");
        last = response.clone();
        if status(&response).starts_with("HTTP/1.1 503") {
            drop(idle);
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(idle);
    panic!("expected 503 while 16 connections are active, last response: {last}");
}
