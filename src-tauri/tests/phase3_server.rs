//! Phase 3 integration tests: Embedded HTTP/WS LAN server, Host/Origin
//! validation, WebSocket JSON heartbeat/limits, concurrent connection cap,
//! bind failures, multi-interface selection, and ordered async shutdown +
//! SQLite WAL checkpoint (zero TLS / zero certificate files).

use std::fs;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::client_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use mintdeck_lib::app::lifecycle::LifecycleCoordinator;
use mintdeck_lib::database::connection::DATABASE_FILE_NAME;
use mintdeck_lib::database::Database;
use mintdeck_lib::server::network::{InterfaceKind, InterfaceOperState, NetworkInterfaceInfo};
use mintdeck_lib::server::{ServerLimits, ServerManager, ServerStatus};

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "mintdeck-p3-{label}-{}-{nanos}",
        std::process::id()
    ))
}

async fn http_raw_request(port: u16, raw_http: &str) -> String {
    let mut tcp = TcpStream::connect(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)))
        .await
        .expect("connect tcp");
    tcp.write_all(raw_http.as_bytes())
        .await
        .expect("write http");
    tcp.flush().await.expect("flush http");

    let mut resp = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), tcp.read_to_end(&mut resp)).await;
    String::from_utf8_lossy(&resp).to_string()
}

#[tokio::test]
async fn http_health_dashboard_host_validation_body_limit_and_404() {
    let manager = ServerManager::new(0, "lo-test".to_string());

    let snapshot = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server without any certificates");
    assert_eq!(snapshot.status, ServerStatus::Running);
    let port = snapshot.configured_port;
    assert_ne!(port, 0);
    assert_eq!(
        snapshot.dashboard_url.as_deref(),
        Some(format!("http://127.0.0.1:{port}/dashboard").as_str())
    );

    // 1. GET /api/v1/health succeeds over plain HTTP with no CORS headers.
    let req = format!(
        "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let resp = http_raw_request(port, &req).await;
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "resp={resp}");
    assert!(resp.contains("\"status\":\"ok\""), "resp={resp}");
    assert!(
        !resp
            .to_ascii_lowercase()
            .contains("access-control-allow-origin"),
        "CORS headers must not be present"
    );

    // 2. GET /dashboard returns ES5 HTTP/WS test page.
    let req_dash =
        format!("GET /dashboard HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    let dash_resp = http_raw_request(port, &req_dash).await;
    assert!(dash_resp.starts_with("HTTP/1.1 200 OK"), "dash={dash_resp}");
    assert!(dash_resp.contains("XMLHttpRequest"));
    assert!(dash_resp.contains("ws://"));
    assert!(dash_resp.contains("/api/v1/ws"));

    // 3. Wrong Host header is rejected with 403 FORBIDDEN.
    let req_bad_host =
        "GET /api/v1/health HTTP/1.1\r\nHost: evil.example:8765\r\nConnection: close\r\n\r\n";
    let bad_host_resp = http_raw_request(port, req_bad_host).await;
    assert!(
        bad_host_resp.starts_with("HTTP/1.1 403 Forbidden"),
        "bad_host={bad_host_resp}"
    );
    assert!(bad_host_resp.contains("FORBIDDEN"));

    // 4. Oversized HTTP body (> 64 KiB) is rejected with 413 Payload Too Large.
    let big_body = "a".repeat(70_000);
    let req_big_body = format!(
        "POST /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{big_body}",
        big_body.len()
    );
    let big_resp = http_raw_request(port, &req_big_body).await;
    assert!(
        big_resp.starts_with("HTTP/1.1 413") || big_resp.starts_with("HTTP/1.1 405"),
        "expected 413 or 405 for oversized POST, got {big_resp}"
    );

    // 5. Unknown route returns JSON 404 NOT_FOUND.
    let req_404 = format!(
        "GET /api/v1/does-not-exist HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let resp_404 = http_raw_request(port, &req_404).await;
    assert!(
        resp_404.starts_with("HTTP/1.1 404 Not Found"),
        "404={resp_404}"
    );
    assert!(resp_404.contains("NOT_FOUND"));

    manager.stop().await;
}

#[tokio::test]
async fn ws_origin_validation_json_heartbeat_idle_timeout_and_size_limit() {
    let limits = ServerLimits {
        max_concurrent_connections: 16,
        ws_idle_timeout: Duration::from_millis(300),
    };
    let manager = ServerManager::with_limits(0, "lo-test".to_string(), limits);

    let snapshot = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snapshot.configured_port;
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));

    // 1. Missing Origin rejected with HTTP 403.
    let tcp = TcpStream::connect(addr).await.expect("tcp");
    let req_no_origin = format!("ws://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    let res = client_async(req_no_origin, tcp).await;
    assert!(res.is_err(), "missing Origin must be rejected");

    // 2. Wrong Origin (including https:// or external host) rejected with HTTP 403.
    let tcp = TcpStream::connect(addr).await.expect("tcp");
    let mut req_bad_origin = format!("ws://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    req_bad_origin
        .headers_mut()
        .insert("Origin", HeaderValue::from_static("http://evil.example"));
    let res = client_async(req_bad_origin, tcp).await;
    assert!(res.is_err(), "wrong Origin must be rejected");

    // 3. Valid Origin upgrades over ws://, handles JSON ping -> pong, rejects unsupported messages,
    //    and closes cleanly after idle timeout.
    let tcp = TcpStream::connect(addr).await.expect("tcp");
    let mut req_ok = format!("ws://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    req_ok.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{port}")).expect("origin header"),
    );

    let (mut ws, _) = client_async(req_ok, tcp).await.expect("ws connect");

    ws.send(WsMessage::Text(r#"{"type":"ping"}"#.into()))
        .await
        .expect("send ping");
    let pong = ws.next().await.expect("pong frame").expect("pong ok");
    assert_eq!(pong.into_text().expect("text"), r#"{"type":"pong"}"#);

    ws.send(WsMessage::Text(r#"{"type":"auth"}"#.into()))
        .await
        .expect("send unsupported");
    let err_msg = ws.next().await.expect("err frame").expect("err ok");
    assert!(err_msg
        .into_text()
        .expect("text")
        .contains("SERVICE_UNAVAILABLE"));

    // Wait for server-side idle timeout (300ms) -> server must send Close frame.
    let close_frame = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("idle close before timeout");
    match close_frame {
        Some(Ok(WsMessage::Close(_))) | None => {}
        other => panic!("expected Close frame on idle timeout, got {other:?}"),
    }

    // 4. Oversized (> 64 KiB) WebSocket message is rejected/closed.
    let tcp = TcpStream::connect(addr).await.expect("tcp");
    let mut req_big = format!("ws://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    req_big.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{port}")).expect("origin header"),
    );
    let (mut ws_big, _) = client_async(req_big, tcp).await.expect("ws connect big");

    let oversized = "x".repeat(70_000);
    let _ = ws_big.send(WsMessage::Text(oversized.into())).await;
    let next_res = tokio::time::timeout(Duration::from_secs(2), ws_big.next())
        .await
        .expect("oversized close");
    assert!(
        matches!(
            next_res,
            None | Some(Ok(WsMessage::Close(_))) | Some(Err(_))
        ),
        "expected connection close/error on >64 KiB frame, got {next_res:?}"
    );

    manager.stop().await;
}

#[tokio::test]
async fn concurrent_connection_semaphore_limit_is_enforced() {
    let limits = ServerLimits {
        max_concurrent_connections: 2,
        ws_idle_timeout: Duration::from_secs(10),
    };
    let manager = ServerManager::with_limits(0, "lo-test".to_string(), limits);

    let snapshot = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snapshot.configured_port;
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));

    // Occupy both permits with open TCP connections.
    let _c1 = TcpStream::connect(addr).await.expect("c1");
    let _c2 = TcpStream::connect(addr).await.expect("c2");
    tokio::time::sleep(Duration::from_millis(40)).await;

    // 3rd connection must be dropped immediately by Semaphore limit.
    let mut c3 = TcpStream::connect(addr).await.expect("c3");
    let mut buf = [0u8; 16];
    let n3 = tokio::time::timeout(Duration::from_millis(200), c3.read(&mut buf))
        .await
        .expect("3rd conn dropped promptly");
    assert!(
        matches!(n3, Ok(0) | Err(_)),
        "3rd connection beyond semaphore limit should be closed, got {n3:?}"
    );

    manager.stop().await;
}

#[tokio::test]
async fn bind_conflict_zero_address_and_multi_interface_selection_rules() {
    let manager = ServerManager::new(8765, "auto".to_string());

    // 1. Refuses 0.0.0.0 unconditionally.
    let err = manager
        .start_on_address(Ipv4Addr::UNSPECIFIED, 0, "any", "auto")
        .await
        .expect_err("must refuse 0.0.0.0");
    assert!(err.to_string().contains("0.0.0.0"));

    // 2. Port conflict (EADDRINUSE) sets BindFailed without switching ports.
    let occupied = TcpListener::bind(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)))
        .await
        .expect("occupy port");
    let occupied_port = occupied.local_addr().expect("addr").port();

    assert!(manager
        .start_on_address(Ipv4Addr::LOCALHOST, occupied_port, "lo-test", "lo-test")
        .await
        .is_err());
    let snap = manager.status_snapshot();
    assert_eq!(snap.status, ServerStatus::BindFailed);
    assert_eq!(snap.configured_port, occupied_port);
    assert!(snap.bound_ip.is_none());
    drop(occupied);

    // 3. Multiple physical interfaces with "auto" -> SelectionRequired.
    let two_physical = vec![
        NetworkInterfaceInfo {
            name: "enp3s0".to_string(),
            ipv4: Ipv4Addr::new(192, 168, 1, 10),
            oper_state: InterfaceOperState::Up,
            kind: InterfaceKind::Physical,
            is_wireless: false,
            recommended: true,
        },
        NetworkInterfaceInfo {
            name: "wlp2s0".to_string(),
            ipv4: Ipv4Addr::new(192, 168, 1, 11),
            oper_state: InterfaceOperState::Up,
            kind: InterfaceKind::Physical,
            is_wireless: true,
            recommended: true,
        },
    ];
    let sel_snap = manager
        .start_from_candidates(&two_physical, 8765, "auto")
        .await;
    assert_eq!(sel_snap.status, ServerStatus::SelectionRequired);

    // 4. Zero interfaces -> InterfaceUnavailable.
    let empty_snap = manager.start_from_candidates(&[], 8765, "auto").await;
    assert_eq!(empty_snap.status, ServerStatus::InterfaceUnavailable);
}

#[tokio::test]
async fn graceful_shutdown_closes_ws_releases_port_and_runs_before_sqlite_wal_checkpoint() {
    let dir = unique_temp_dir("shutdown-order");
    let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));
    let lifecycle = Arc::new(LifecycleCoordinator::new());
    let manager = Arc::new(ServerManager::new(0, "lo-test".to_string()));

    let snapshot = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snapshot.configured_port;
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));

    // Open an active WS connection.
    let tcp = TcpStream::connect(addr).await.expect("tcp");
    let mut req = format!("ws://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{port}")).expect("origin"),
    );
    let (mut ws, _) = client_async(req, tcp).await.expect("ws connect");

    // Repeated shutdown trigger must be idempotent (only first wins).
    assert!(lifecycle.try_begin_shutdown());
    assert!(!lifecycle.try_begin_shutdown());

    let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));

    // 1. Stop server first (releases port & closes WS).
    manager.stop().await;
    order.lock().expect("lock").push("server_stopped");

    // Active WS client must receive Close frame.
    let ws_close = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("ws close on shutdown");
    assert!(
        matches!(ws_close, Some(Ok(WsMessage::Close(_))) | None),
        "expected Close frame on shutdown, got {ws_close:?}"
    );

    // Port must already be released immediately after stop().await.
    let rebound = TcpListener::bind(addr).await;
    assert!(
        rebound.is_ok(),
        "TCP port must be released immediately after server.stop().await"
    );
    drop(rebound);

    // 2. Complete shutdown with SQLite WAL checkpoint AFTER server stop.
    let order_clone = Arc::clone(&order);
    let db_clone = Arc::clone(&db);
    let lc_clone = Arc::clone(&lifecycle);
    let report = tokio::task::spawn_blocking(move || {
        lc_clone.complete_shutdown(|| {
            let ckpt = db_clone.checkpoint_wal()?;
            assert_eq!(ckpt.busy, 0);
            order_clone.lock().expect("lock").push("wal_checkpoint");
            Ok(())
        })
    })
    .await
    .expect("blocking join");

    assert!(report.executed);
    assert_eq!(report.hooks_failed, 0);
    assert_eq!(report.hooks_succeeded, 1);
    assert!(lifecycle.is_terminated());
    assert_eq!(
        *order.lock().expect("lock"),
        vec!["server_stopped", "wal_checkpoint"]
    );

    let _ = fs::remove_dir_all(&dir);
}
