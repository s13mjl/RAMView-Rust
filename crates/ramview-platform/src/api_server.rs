use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use base64::Engine;
use chrono::{DateTime, Local, Utc};
use ramview_core::models::{
    AppSettings, MemorySnapshot, ProcessMemoryInfo, SystemMemoryVisualState,
};
use ramview_core::terminate::is_api_protected;
use serde::Serialize;

use crate::process_monitor::{process_name_for_pid, ProcessMonitor};
use crate::ram_monitor::RAMMonitor;
use crate::terminator::{ProcessTerminator, TerminateOutcome};

const DEFAULT_PORT: u16 = 51888;
const MAX_HEADER_BYTES: usize = 1024 * 1024;
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 16;

/// One completed poll cycle shared by the HUD and the local API.
/// Icon bytes are `Arc<[u8]>` and their base64 forms are computed at most once
/// per snapshot, on first API request.
pub struct SharedSnapshot {
    pub snapshot: MemorySnapshot,
    pub processes: Arc<Vec<ProcessMemoryInfo>>,
    pub visual_state: SystemMemoryVisualState,
    /// System memory usage percentage samples, oldest first (up to 120 points).
    pub history: Vec<f32>,
    encoded_icons: OnceLock<Vec<Option<String>>>,
}

impl SharedSnapshot {
    pub fn new(
        snapshot: MemorySnapshot,
        processes: Vec<ProcessMemoryInfo>,
        visual_state: SystemMemoryVisualState,
    ) -> Self {
        Self {
            snapshot,
            processes: Arc::new(processes),
            visual_state,
            history: Vec::new(),
            encoded_icons: OnceLock::new(),
        }
    }

    pub fn encoded_icons(&self) -> &[Option<String>] {
        self.encoded_icons.get_or_init(|| {
            self.processes
                .iter()
                .map(|info| {
                    info.icon_png_bytes
                        .as_ref()
                        .map(|bytes| base64::engine::general_purpose::STANDARD.encode(&bytes[..]))
                })
                .collect()
        })
    }
}

/// Latest published snapshot; the poll worker writes, the API server reads.
pub type SnapshotCache = Arc<RwLock<Option<Arc<SharedSnapshot>>>>;

pub fn new_snapshot_cache() -> SnapshotCache {
    Arc::new(RwLock::new(None))
}

pub fn publish_snapshot(cache: &SnapshotCache, shared: Arc<SharedSnapshot>) {
    if let Ok(mut guard) = cache.write() {
        *guard = Some(shared);
    }
}

/// Runtime policy for the local HTTP API, mirrored from settings.json.
#[derive(Clone, Debug, PartialEq)]
pub struct ApiPolicy {
    pub enabled: bool,
    pub allow_remote_kill: bool,
    pub token: String,
}

impl Default for ApiPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_remote_kill: false,
            token: String::new(),
        }
    }
}

impl ApiPolicy {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            enabled: settings.local_api_enabled,
            allow_remote_kill: settings.allow_remote_kill,
            token: settings.api_token.clone(),
        }
    }
}

/// Generates a random 128-bit hex token for the `X-RamView-Token` kill header.
pub fn generate_api_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::time::{SystemTime, UNIX_EPOCH};

    let mut token = String::with_capacity(32);
    for round in 0u8..2 {
        let state = std::collections::hash_map::RandomState::new();
        let mut hasher = state.build_hasher();
        hasher.write_u128(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0),
        );
        hasher.write_u32(std::process::id());
        hasher.write_u8(round);
        token.push_str(&format!("{:016x}", hasher.finish()));
    }
    token
}

/// Lightweight local HTTP server enabling web frontends and browser visualizers
/// to stream live, real hardware RAM metrics and process data.
pub struct LocalApiServer {
    port: u16,
    bound: Vec<SocketAddr>,
    running: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl LocalApiServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Addresses this server actually bound; empty when the API is disabled or
    /// every loopback bind failed.
    pub fn bound_addresses(&self) -> &[SocketAddr] {
        &self.bound
    }

    pub fn start(
        ram_monitor: Arc<RAMMonitor>,
        process_monitor: Arc<ProcessMonitor>,
        terminator: Arc<ProcessTerminator>,
        cache: SnapshotCache,
        policy: Arc<Mutex<ApiPolicy>>,
    ) -> Self {
        Self::start_on_port(
            ram_monitor,
            process_monitor,
            terminator,
            cache,
            DEFAULT_PORT,
            policy,
        )
    }

    pub fn start_on_port(
        ram_monitor: Arc<RAMMonitor>,
        process_monitor: Arc<ProcessMonitor>,
        terminator: Arc<ProcessTerminator>,
        cache: SnapshotCache,
        port: u16,
        policy: Arc<Mutex<ApiPolicy>>,
    ) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let active = Arc::new(AtomicUsize::new(0));
        let mut threads = Vec::new();
        let mut bound = Vec::new();
        let mut bound_port = port;

        let enabled = policy.lock().map(|policy| policy.enabled).unwrap_or(true);
        if enabled {
            // Bind IPv4 first so an ephemeral port (0) is resolved once and reused for IPv6.
            let mut listeners = Vec::new();
            if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) {
                if let Ok(address) = listener.local_addr() {
                    bound_port = address.port();
                    listeners.push((listener, address));
                }
            }
            if let Ok(listener) = TcpListener::bind(("::1", bound_port)) {
                if let Ok(address) = listener.local_addr() {
                    listeners.push((listener, address));
                }
            }

            for (listener, address) in listeners {
                if listener.set_nonblocking(true).is_err() {
                    continue;
                }
                bound.push(address);

                let running_flag = running.clone();
                let active = active.clone();
                let ram = ram_monitor.clone();
                let monitor = process_monitor.clone();
                let term = terminator.clone();
                let cache = cache.clone();
                let policy = policy.clone();

                threads.push(std::thread::spawn(move || {
                    while running_flag.load(Ordering::Relaxed) {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                                    active.fetch_sub(1, Ordering::AcqRel);
                                    let mut stream = stream;
                                    let _ = stream.set_nonblocking(false);
                                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                                    let response = json_error(
                                        503,
                                        "Service Unavailable",
                                        "Too many concurrent connections",
                                    );
                                    write_response(&mut stream, &response);
                                    continue;
                                }

                                let guard = ActiveGuard(active.clone());
                                let ram = ram.clone();
                                let monitor = monitor.clone();
                                let term = term.clone();
                                let cache = cache.clone();
                                let policy = policy.clone();
                                std::thread::spawn(move || {
                                    let _guard = guard;
                                    let _ = stream.set_nonblocking(false);
                                    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                                    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                                    handle_connection(
                                        stream, &ram, &monitor, &term, &cache, bound_port, &policy,
                                    );
                                });
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(50));
                            }
                            Err(_) => {
                                if !running_flag.load(Ordering::Relaxed) {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(50));
                            }
                        }
                    }
                }));
            }
        }

        Self {
            port: bound_port,
            bound,
            running,
            threads,
        }
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

impl Drop for LocalApiServer {
    fn drop(&mut self) {
        self.stop();
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

struct ActiveGuard(Arc<AtomicUsize>);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct HttpRequest {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn query_param(&self, name: &str) -> Option<&str> {
        self.query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            if key.eq_ignore_ascii_case(name) {
                Some(value)
            } else {
                None
            }
        })
    }
}

struct HttpResponse {
    status: u16,
    reason: &'static str,
    content_type: Option<&'static str>,
    body: Vec<u8>,
    cors: bool,
    extra_headers: Vec<(String, String)>,
}

impl HttpResponse {
    fn json(status: u16, reason: &'static str, body: String) -> Self {
        Self {
            status,
            reason,
            content_type: Some("application/json"),
            body: body.into_bytes(),
            cors: true,
            extra_headers: Vec::new(),
        }
    }

    fn empty(status: u16, reason: &'static str) -> Self {
        Self {
            status,
            reason,
            content_type: None,
            body: Vec::new(),
            cors: true,
            extra_headers: Vec::new(),
        }
    }

    fn without_cors(mut self) -> Self {
        self.cors = false;
        self
    }
}

enum ReadError {
    Closed,
    HeaderTooLarge,
    BadRequest,
    BodyTooLarge,
}

fn handle_connection(
    mut stream: TcpStream,
    ram_monitor: &RAMMonitor,
    process_monitor: &ProcessMonitor,
    terminator: &ProcessTerminator,
    cache: &SnapshotCache,
    port: u16,
    policy: &Arc<Mutex<ApiPolicy>>,
) {
    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(ReadError::Closed) => return,
        Err(ReadError::HeaderTooLarge) => {
            write_response(
                &mut stream,
                &HttpResponse::empty(431, "Request Header Fields Too Large").without_cors(),
            );
            return;
        }
        Err(ReadError::BodyTooLarge) => {
            let response = json_error(
                413,
                "Payload Too Large",
                "Request body exceeds the 64 KB limit",
            );
            write_response(&mut stream, &response);
            return;
        }
        Err(ReadError::BadRequest) => {
            let response = json_error(400, "Bad Request", "Malformed HTTP request");
            write_response(&mut stream, &response);
            return;
        }
    };

    let response = route(
        &request,
        port,
        policy,
        cache,
        ram_monitor,
        process_monitor,
        terminator,
    );
    write_response(&mut stream, &response);
}

fn read_request(stream: &mut TcpStream) -> Result<HttpRequest, ReadError> {
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end;

    loop {
        let n = stream.read(&mut chunk).map_err(|_| ReadError::Closed)?;
        if n == 0 {
            return Err(ReadError::Closed);
        }
        buffer.extend_from_slice(&chunk[..n]);

        if let Some(position) = find_subsequence(&buffer, b"\r\n\r\n") {
            head_end = position;
            break;
        }
        if buffer.len() > MAX_HEADER_BYTES {
            return Err(ReadError::HeaderTooLarge);
        }
    }

    let head = String::from_utf8_lossy(&buffer[..head_end]).to_string();
    let mut lines = head.split("\r\n");

    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_uppercase();
    let target = parts.next().unwrap_or("");
    if method.is_empty() || target.is_empty() {
        return Err(ReadError::BadRequest);
    }

    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_lowercase(), query.to_string()),
        None => (target.to_lowercase(), String::new()),
    };

    let mut headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }

    let content_length = match headers.iter().find(|(name, _)| name == "content-length") {
        Some((_, value)) => value.parse::<usize>().map_err(|_| ReadError::BadRequest)?,
        None => 0,
    };
    if content_length > MAX_BODY_BYTES {
        return Err(ReadError::BodyTooLarge);
    }

    let mut body: Vec<u8> = buffer[(head_end + 4).min(buffer.len())..].to_vec();
    if body.len() > MAX_BODY_BYTES {
        return Err(ReadError::BodyTooLarge);
    }
    while body.len() < content_length {
        let n = stream.read(&mut chunk).map_err(|_| ReadError::Closed)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
        if body.len() > MAX_BODY_BYTES {
            return Err(ReadError::BodyTooLarge);
        }
    }
    body.truncate(content_length);

    Ok(HttpRequest {
        method,
        path,
        query,
        headers,
        body,
    })
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// DNS-rebinding guard: only loopback host names for the port we actually bound.
fn host_allowed(host: &str, port: u16) -> bool {
    let host = host.trim();
    let port = port.to_string();
    ["127.0.0.1", "localhost", "[::1]"]
        .iter()
        .any(|name| host.eq_ignore_ascii_case(&format!("{name}:{port}")))
}

fn method_not_allowed(allow: &str) -> HttpResponse {
    let mut response = json_error(
        405,
        "Method Not Allowed",
        "Method not allowed for this endpoint",
    );
    response
        .extra_headers
        .push(("Allow".to_string(), allow.to_string()));
    response
}

fn route(
    request: &HttpRequest,
    port: u16,
    policy: &Arc<Mutex<ApiPolicy>>,
    cache: &SnapshotCache,
    ram_monitor: &RAMMonitor,
    process_monitor: &ProcessMonitor,
    terminator: &ProcessTerminator,
) -> HttpResponse {
    let host = request.header("host").unwrap_or("");
    if !host_allowed(host, port) {
        return json_error(403, "Forbidden", "Host header is not allowed");
    }

    if request.method == "OPTIONS" {
        let response = HttpResponse::empty(204, "No Content");
        return if request.path == "/api/kill" {
            response.without_cors()
        } else {
            response
        };
    }

    match request.path.as_str() {
        "/api/snapshot" => {
            if request.method != "GET" {
                return method_not_allowed("GET, OPTIONS");
            }
            handle_snapshot(cache, ram_monitor, process_monitor, request)
        }
        "/api/kill" => {
            if request.method != "POST" {
                return method_not_allowed("POST, OPTIONS").without_cors();
            }
            let policy = policy
                .lock()
                .map(|policy| policy.clone())
                .unwrap_or_default();
            if !policy.allow_remote_kill {
                return json_error(
                    403,
                    "Forbidden",
                    "Remote process termination is disabled. Set \"AllowRemoteKill\": true in settings.json to enable it.",
                )
                .without_cors();
            }
            if policy.token.trim().is_empty()
                || request.header("x-ramview-token").unwrap_or("") != policy.token
            {
                return json_error(
                    403,
                    "Forbidden",
                    "Missing or invalid X-RamView-Token header",
                )
                .without_cors();
            }
            handle_kill_process(&request.body, terminator).without_cors()
        }
        "/api/health" => {
            if request.method != "GET" {
                return method_not_allowed("GET, OPTIONS");
            }
            let body = serde_json::json!({
                "status": "ok",
                "service": "RAMView Local Agent",
                "port": port
            })
            .to_string();
            HttpResponse::json(200, "OK", body)
        }
        _ => HttpResponse::empty(404, "Not Found"),
    }
}

fn build_fallback_snapshot(
    ram_monitor: &RAMMonitor,
    process_monitor: &ProcessMonitor,
) -> SharedSnapshot {
    let mut snapshot = ram_monitor.get_system_memory_snapshot();
    let processes = process_monitor.get_processes(true, true, "All");
    snapshot.total_tracked_bytes = processes.iter().map(|process| process.working_set64).sum();
    SharedSnapshot::new(snapshot, processes, SystemMemoryVisualState::Normal)
}

fn handle_snapshot(
    cache: &SnapshotCache,
    ram_monitor: &RAMMonitor,
    process_monitor: &ProcessMonitor,
    request: &HttpRequest,
) -> HttpResponse {
    // Reuse the poll worker's latest snapshot; only fall back to a direct
    // enumeration if no poll has completed yet (first ~150 ms after startup).
    let cached = cache.read().ok().and_then(|guard| guard.clone());
    let shared =
        cached.unwrap_or_else(|| Arc::new(build_fallback_snapshot(ram_monitor, process_monitor)));

    let etag = format!("\"{}\"", shared.snapshot.timestamp.timestamp_millis());
    if let Some(if_none_match) = request.header("if-none-match") {
        if if_none_match.trim() == etag {
            let mut response = HttpResponse::empty(304, "Not Modified");
            response.extra_headers.push(("ETag".to_string(), etag));
            return response;
        }
    }

    let include_icons = request
        .query_param("icons")
        .map(|value| value != "0" && !value.eq_ignore_ascii_case("false"))
        .unwrap_or(true);
    let encoded_icons = shared.encoded_icons();
    let processes: Vec<ProcessDto<'_>> = shared
        .processes
        .iter()
        .enumerate()
        .map(|(index, info)| {
            let icon = if include_icons {
                encoded_icons.get(index).and_then(|value| value.as_deref())
            } else {
                None
            };
            ProcessDto::from_process(info, icon)
        })
        .collect();

    let memory = &shared.snapshot;
    let payload = SnapshotPayload {
        total_physical_bytes: memory.total_physical_bytes,
        used_physical_bytes: memory.used_physical_bytes,
        available_physical_bytes: memory.available_physical_bytes,
        system_memory_usage_percentage: memory.system_memory_usage_percentage(),
        summary_text: memory.summary_text(),
        formatted_total: memory.formatted_total(),
        formatted_used: memory.formatted_used(),
        formatted_available: memory.formatted_available(),
        history: &shared.history,
        processes,
    };

    match serde_json::to_string(&payload) {
        Ok(json) => {
            let mut response = HttpResponse::json(200, "OK", json);
            response.extra_headers.push(("ETag".to_string(), etag));
            response
        }
        Err(error) => HttpResponse::json(500, "Internal Server Error", error.to_string()),
    }
}

fn handle_kill_process(body: &[u8], terminator: &ProcessTerminator) -> HttpResponse {
    let json: serde_json::Value = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(error) => return json_error(400, "Bad Request", &error.to_string()),
    };

    let Some(pid_value) = json.get("pid") else {
        return json_error(400, "Bad Request", "Missing 'pid' in request body");
    };

    let Some(pid) = pid_value.as_u64() else {
        return json_error(
            400,
            "Bad Request",
            "The JSON value could not be converted to System.Int32.",
        );
    };
    let pid = pid as u32;

    let Some(process_name) = process_name_for_pid(pid) else {
        return json_success("Process already exited");
    };

    // Safety check: block protected system processes
    if is_api_protected(&process_name) {
        return json_error(
            403,
            "Forbidden",
            &format!("Cannot terminate protected system process '{process_name}'"),
        );
    }

    match terminator.terminate_tree(pid) {
        TerminateOutcome::Terminated => {
            json_success(&format!("Process '{process_name}' (PID {pid}) terminated"))
        }
        TerminateOutcome::AlreadyExited => json_success("Process already exited"),
        TerminateOutcome::AccessDenied => json_error(
            403,
            "Forbidden",
            "Access denied: Access is denied.. Run RAMView as Administrator to terminate elevated processes.",
        ),
        TerminateOutcome::Failed => json_error(
            500,
            "Internal Server Error",
            &format!("Could not terminate process '{process_name}' (PID {pid})."),
        ),
    }
}

fn json_success(message: &str) -> HttpResponse {
    let body = serde_json::json!({ "success": true, "message": message }).to_string();
    HttpResponse::json(200, "OK", body)
}

fn json_error(status: u16, reason: &'static str, message: &str) -> HttpResponse {
    let body = serde_json::json!({ "success": false, "error": message }).to_string();
    HttpResponse::json(status, reason, body)
}

fn write_response(stream: &mut TcpStream, response: &HttpResponse) {
    let mut head = format!("HTTP/1.1 {} {}\r\n", response.status, response.reason);
    if response.cors {
        head.push_str("Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\n");
    }
    for (name, value) in &response.extra_headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }

    if let Some(content_type) = response.content_type {
        head.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        response.body.len()
    ));

    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&response.body);
    let _ = stream.flush();
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotPayload<'a> {
    total_physical_bytes: u64,
    used_physical_bytes: u64,
    available_physical_bytes: u64,
    system_memory_usage_percentage: f64,
    summary_text: String,
    formatted_total: String,
    formatted_used: String,
    formatted_available: String,
    /// Recent system memory usage percentages (oldest first).
    history: &'a [f32],
    processes: Vec<ProcessDto<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProcessDto<'a> {
    process_id: u32,
    process_name: &'a str,
    working_set64: i64,
    private_bytes: i64,
    percentage_of_tracked: f64,
    executable_path: Option<&'a str>,
    icon_png_bytes: Option<&'a str>,
    is_responding: bool,
    start_time: Option<String>,
    timestamp: String,
    instance_count: i32,
    formatted_memory: String,
    formatted_percentage: String,
}

impl<'a> ProcessDto<'a> {
    fn from_process(info: &'a ProcessMemoryInfo, icon_png_bytes: Option<&'a str>) -> Self {
        Self {
            process_id: info.process_id,
            process_name: &info.process_name,
            working_set64: info.working_set64,
            private_bytes: info.private_bytes,
            percentage_of_tracked: info.percentage_of_tracked,
            executable_path: info.executable_path.as_deref(),
            icon_png_bytes,
            is_responding: info.is_responding,
            start_time: info.start_time.map(format_local),
            timestamp: format_utc(info.timestamp),
            instance_count: info.instance_count,
            formatted_memory: info.formatted_memory(),
            formatted_percentage: info.formatted_percentage(),
        }
    }
}

fn format_local(value: DateTime<Local>) -> String {
    value.to_rfc3339()
}

fn format_utc(value: DateTime<Utc>) -> String {
    value.to_rfc3339()
}
