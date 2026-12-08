mod collector;

use collector::CollectorState;
use serde::{Deserialize, Serialize};
use ssd_guardian_core::fixtures::{
    crystaldiskinfo_hfs512_input, curious_app_writes_fixture_input, quiet_idle_fixture_input,
    urgent_critical_fixture_input,
};
use ssd_guardian_core::{analyze_drive, DriveAnalysisInput};
use ssd_guardian_service::ipc::{
    query_named_pipe, HistoryPayload, IpcRequest, IpcResponse, ServiceRuntimeStatus,
    NAMED_PIPE_PATH,
};
use ssd_guardian_storage::GuardianStore;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Serialize)]
struct ScenarioOption {
    id: &'static str,
    label: &'static str,
    description: &'static str,
    is_fixture: bool,
}

#[derive(Deserialize)]
struct AckAlertPayload {
    alert_id: i64,
}

struct ServerContext {
    collector: CollectorState,
    fallback_store: Mutex<Option<GuardianStore>>,
    db_path_str: String,
}

impl ServerContext {
    fn new() -> Self {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let db_path = std::env::var("SSD_GUARDIAN_DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| local_app_data.join("SSDGuardian").join("ssd_guardian.db"));
        let db_path_str = db_path.display().to_string();
        let store = GuardianStore::open(&db_path, 30).ok();
        Self {
            collector: CollectorState::new(),
            fallback_store: Mutex::new(store),
            db_path_str,
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--fixture-json") {
        let report = analyze_drive(&crystaldiskinfo_hfs512_input());
        println!(
            "{}",
            serde_json::to_string_pretty(&report).expect("serialize fixture report")
        );
        return;
    }

    let ctx = Arc::new(ServerContext::new());
    if args.iter().any(|a| a == "--live-json") {
        let input = ctx
            .collector
            .collect_live_windows_drive()
            .expect("collect live drive telemetry");
        let report = analyze_drive(&input);
        println!(
            "{}",
            serde_json::to_string_pretty(&report).expect("serialize live report")
        );
        return;
    }

    let port = std::env::var("SSD_GUARDIAN_PORT").unwrap_or_else(|_| "3478".to_string());
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).expect("Failed to bind SSD Guardian server");
    println!("SSD Guardian HTTP UI bridge listening on http://{addr}");

    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let c = Arc::clone(&ctx);
                thread::spawn(move || {
                    if let Err(err) = handle_connection(s, &c) {
                        eprintln!("Request error: {err}");
                    }
                });
            }
            Err(err) => eprintln!("Accept error: {err}"),
        }
    }
}

fn handle_connection(mut stream: TcpStream, ctx: &ServerContext) -> std::io::Result<()> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end;

    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_double_crlf(&buffer) {
            header_end = pos + 4;
            break;
        }
        if buffer.len() > 64 * 1024 {
            return send_response(
                &mut stream,
                431,
                "application/json",
                br#"{"error":"Headers too large"}"#,
            );
        }
    }

    let (method, target, content_length) = {
        let header_str = String::from_utf8_lossy(&buffer[..header_end]);
        let mut lines = header_str.lines();
        let request_line = lines.next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("/").to_string();

        let content_length: usize = lines
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                if k.eq_ignore_ascii_case("content-length") {
                    v.trim().parse().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        (method, target, content_length)
    };

    while buffer.len() < header_end + content_length {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..n]);
    }
    let body = &buffer[header_end..buffer.len().min(header_end + content_length)];

    if method == "OPTIONS" {
        return send_response(&mut stream, 204, "text/plain", b"");
    }

    let (path, query) = target.split_once('?').unwrap_or((&target, ""));

    match (method.as_str(), path) {
        ("GET", "/api/health") => {
            send_response(&mut stream, 200, "application/json", br#"{"status":"ok"}"#)
        }
        ("GET", "/api/scenarios") => {
            let scenarios = vec![
                ScenarioOption {
                    id: "live",
                    label: "This PC (Live Hardware & Service IPC)",
                    description: "Queries background service over restricted Named Pipe IPC (or local NVMe IOCTL fallback).",
                    is_fixture: false,
                },
                ScenarioOption {
                    id: "crystaldiskinfo",
                    label: "HFS512GEJ9X125N (Reference Fixture)",
                    description: "CrystalDiskInfo real-world test fixture: 89% health, 64°C warm, 86 TB written, 370 unsafe shutdowns.",
                    is_fixture: true,
                },
                ScenarioOption {
                    id: "idle",
                    label: "Quiet Cool Idle (Fixture)",
                    description: "Healthy drive resting at 38°C with minimal background disk activity.",
                    is_fixture: true,
                },
                ScenarioOption {
                    id: "curious",
                    label: "Elevated App Writes (Fixture)",
                    description: "Healthy drive where Docker is writing 18 GB in 30 minutes.",
                    is_fixture: true,
                },
                ScenarioOption {
                    id: "urgent",
                    label: "Critical Warning (Fixture)",
                    description: "Simulated hardware critical warning and increasing media errors.",
                    is_fixture: true,
                },
            ];
            let json = serde_json::to_vec(&scenarios).unwrap_or_default();
            send_response(&mut stream, 200, "application/json", &json)
        }
        ("GET", "/api/report") => {
            let scenario = query
                .split('&')
                .find_map(|pair| pair.strip_prefix("scenario="))
                .unwrap_or("crystaldiskinfo");

            if scenario == "live" {
                // Prefer the unprivileged Named Pipe IPC to the Windows background monitoring service.
                if let Ok(IpcResponse::Report { report }) =
                    query_named_pipe(NAMED_PIPE_PATH, &IpcRequest::GetLatestReport)
                {
                    let json = serde_json::to_vec(&report).unwrap_or_default();
                    return send_response(&mut stream, 200, "application/json", &json);
                }

                // Fallback to embedded non-admin collector if background service is not running.
                match ctx.collector.collect_live_windows_drive() {
                    Ok(input) => {
                        let report = analyze_drive(&input);
                        let json = serde_json::to_vec(&report).unwrap_or_default();
                        return send_response(&mut stream, 200, "application/json", &json);
                    }
                    Err(err) => {
                        let payload = serde_json::json!({ "error": err });
                        let json = serde_json::to_vec(&payload).unwrap_or_default();
                        return send_response(&mut stream, 502, "application/json", &json);
                    }
                }
            }

            let input = match scenario {
                "idle" => quiet_idle_fixture_input(),
                "curious" => curious_app_writes_fixture_input(),
                "urgent" => urgent_critical_fixture_input(),
                _ => crystaldiskinfo_hfs512_input(),
            };
            let report = analyze_drive(&input);
            let json = serde_json::to_vec(&report).unwrap_or_default();
            send_response(&mut stream, 200, "application/json", &json)
        }
        ("GET", "/api/history") => {
            if let Ok(IpcResponse::History { history }) = query_named_pipe(
                NAMED_PIPE_PATH,
                &IpcRequest::GetHistory {
                    drive_key: String::new(),
                    limit: 120,
                },
            ) {
                let json = serde_json::to_vec(&history).unwrap_or_default();
                return send_response(&mut stream, 200, "application/json", &json);
            }

            // Read directly from SQLite WAL store if service pipe is offline.
            let history = if let Ok(guard) = ctx.fallback_store.lock() {
                if let Some(store) = guard.as_ref() {
                    let dk = store
                        .latest_drive_key()
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| "PhysicalDrive0".to_string());
                    HistoryPayload {
                        health_points: store.recent_health_points(&dk, 120).unwrap_or_default(),
                        daily_writes: store.daily_write_totals(&dk, 30).unwrap_or_default(),
                        alerts: store.recent_alerts(25).unwrap_or_default(),
                    }
                } else {
                    HistoryPayload {
                        health_points: vec![],
                        daily_writes: vec![],
                        alerts: vec![],
                    }
                }
            } else {
                HistoryPayload {
                    health_points: vec![],
                    daily_writes: vec![],
                    alerts: vec![],
                }
            };
            let json = serde_json::to_vec(&history).unwrap_or_default();
            send_response(&mut stream, 200, "application/json", &json)
        }
        ("GET", "/api/service-status") => {
            let status = match query_named_pipe(NAMED_PIPE_PATH, &IpcRequest::GetStatus) {
                Ok(IpcResponse::Status { status }) => status,
                _ => {
                    let tx_count = ctx
                        .fallback_store
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|s| s.transactions_committed))
                        .unwrap_or(0);
                    ServiceRuntimeStatus {
                        service_mode: "Standalone HTTP Bridge (Background Service Offline)".to_string(),
                        running: false,
                        uptime_secs: 0,
                        db_path: ctx.db_path_str.clone(),
                        db_transactions_committed: tx_count,
                        db_pending_items: 0,
                        etw_status: "Unavailable (Start ssd-guardian-service for background ETW/WAL)".to_string(),
                        etw_queue_depth: 0,
                        etw_queue_capacity: 8192,
                        etw_dropped_events: 0,
                        polls_completed: 0,
                        last_poll_utc: None,
                        last_error: None,
                    }
                }
            };
            let json = serde_json::to_vec(&status).unwrap_or_default();
            send_response(&mut stream, 200, "application/json", &json)
        }
        ("POST", "/api/alerts/ack") => match serde_json::from_slice::<AckAlertPayload>(body) {
            Ok(p) => {
                let ack = if let Ok(IpcResponse::Ack { acknowledged }) = query_named_pipe(
                    NAMED_PIPE_PATH,
                    &IpcRequest::AcknowledgeAlert {
                        alert_id: p.alert_id,
                    },
                ) {
                    acknowledged
                } else if let Ok(mut guard) = ctx.fallback_store.lock() {
                    guard
                        .as_mut()
                        .and_then(|s| s.acknowledge_alert(p.alert_id).ok())
                        .unwrap_or(false)
                } else {
                    false
                };
                let json = serde_json::to_vec(&serde_json::json!({ "acknowledged": ack }))
                    .unwrap_or_default();
                send_response(&mut stream, 200, "application/json", &json)
            }
            Err(err) => {
                let json = serde_json::to_vec(
                    &serde_json::json!({ "error": format!("Invalid ack payload: {err}") }),
                )
                .unwrap_or_default();
                send_response(&mut stream, 400, "application/json", &json)
            }
        },
        ("POST", "/api/analyze") => match serde_json::from_slice::<DriveAnalysisInput>(body) {
            Ok(input) => {
                let report = analyze_drive(&input);
                let json = serde_json::to_vec(&report).unwrap_or_default();
                send_response(&mut stream, 200, "application/json", &json)
            }
            Err(err) => {
                let payload =
                    serde_json::json!({ "error": format!("Invalid analysis payload: {err}") });
                let json = serde_json::to_vec(&payload).unwrap_or_default();
                send_response(&mut stream, 400, "application/json", &json)
            }
        },
        ("GET", _) => serve_static(&mut stream, path),
        _ => send_response(
            &mut stream,
            404,
            "application/json",
            br#"{"error":"Not found"}"#,
        ),
    }
}

fn find_double_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn serve_static(stream: &mut TcpStream, req_path: &str) -> std::io::Result<()> {
    let dist_dir = PathBuf::from("dist");
    if !dist_dir.exists() {
        return send_response(
            stream,
            404,
            "text/plain",
            b"Frontend dist/ not built yet. Run `npm run build` or `npm run dev`.",
        );
    }

    let rel = req_path.trim_start_matches('/');
    let candidate = if rel.is_empty() {
        dist_dir.join("index.html")
    } else {
        dist_dir.join(rel)
    };

    let Ok(canon_dist) = fs::canonicalize(&dist_dir) else {
        return send_response(stream, 404, "text/plain", b"Not found");
    };
    let target = match fs::canonicalize(&candidate) {
        Ok(p) if p.starts_with(&canon_dist) && p.is_file() => p,
        _ => dist_dir.join("index.html"),
    };

    match fs::read(&target) {
        Ok(bytes) => send_response(stream, 200, content_type_for(&target), &bytes),
        Err(_) => send_response(stream, 404, "text/plain", b"Not found"),
    }
}

fn content_type_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

fn send_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let status_text = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        431 => "Request Header Fields Too Large",
        502 => "Bad Gateway",
        _ => "Internal Server Error",
    };

    let headers = format!(
        "HTTP/1.1 {status} {status_text}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(headers.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}
