//! Phase 3 integration tests: Embedded HTTPS/WSS server, Local CA TLS,
//! Host/Origin validation, WebSocket heartbeat/limits, bind failures,
//! multi-interface selection, and ordered async shutdown + SQLite WAL checkpoint.

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::client_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use mintdeck_lib::app::lifecycle::LifecycleCoordinator;
use mintdeck_lib::database::connection::DATABASE_FILE_NAME;
use mintdeck_lib::database::Database;
use mintdeck_lib::security::pki;
use mintdeck_lib::server::network::{InterfaceKind, InterfaceOperState, NetworkInterfaceInfo};
use mintdeck_lib::server::tls::ensure_crypto_provider;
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

fn build_trusted_client_config(ca_cert_path: &std::path::Path) -> Arc<ClientConfig> {
    ensure_crypto_provider();
    let pem_bytes = fs::read(ca_cert_path).expect("read ca.crt");
    let ca_certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(&pem_bytes)
        .collect::<Result<Vec<_>, _>>()
        .expect("parse ca.crt PEM");
    let mut roots = RootCertStore::empty();
    for cert in ca_certs {
        roots.add(cert).expect("add root CA");
    }
    Arc::new(
        ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

fn build_untrusted_client_config() -> Arc<ClientConfig> {
    ensure_crypto_provider();
    let roots = RootCertStore::empty();
    Arc::new(
        ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

async fn connect_tls_localhost(
    port: u16,
    client_config: Arc<ClientConfig>,
) -> tokio_rustls::client::TlsStream<TcpStream> {
    let tcp = TcpStream::connect(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)))
        .await
        .expect("connect tcp");
    let connector = TlsConnector::from(client_config);
    let server_name = ServerName::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST).into());
    connector
        .connect(server_name, tcp)
        .await
        .expect("tls connect")
}

async fn https_raw_request(
    port: u16,
    client_config: Arc<ClientConfig>,
    raw_http: &str,
) -> (usize, String) {
    let mut tls = connect_tls_localhost(port, client_config).await;

    let peer_chain_len = tls
        .get_ref()
        .1
        .peer_certificates()
        .map(|c| c.len())
        .unwrap_or(0);

    tls.write_all(raw_http.as_bytes())
        .await
        .expect("write http");
    tls.flush().await.expect("flush http");

    let mut resp = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), tls.read_to_end(&mut resp)).await;
    (peer_chain_len, String::from_utf8_lossy(&resp).to_string())
}

#[tokio::test]
async fn https_trusted_and_untrusted_host_validation_and_leaf_only_chain() {
    let dir = unique_temp_dir("https-tls");
    let certs_dir = dir.join("certs");
    let manager = ServerManager::new(certs_dir.clone(), 0, "lo-test".to_string());

    let snapshot = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    assert_eq!(snapshot.status, ServerStatus::Running);
    let port = snapshot.configured_port;
    assert_ne!(port, 0);

    let trusted = build_trusted_client_config(&certs_dir.join(pki::CA_CERT_FILE));

    // 1. Trusted CA GET /api/v1/health succeeds AND server sends ONLY leaf cert (chain len == 1).
    let req = format!(
        "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let (chain_len, resp) = https_raw_request(port, Arc::clone(&trusted), &req).await;
    assert_eq!(
        chain_len, 1,
        "server TLS handshake must send ONLY the leaf certificate, not the Root CA"
    );
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "resp={resp}");
    assert!(resp.contains("\"status\":\"ok\""), "resp={resp}");
    assert!(
        !resp
            .to_ascii_lowercase()
            .contains("access-control-allow-origin"),
        "CORS headers must not be present"
    );

    // 2. Trusted CA GET /dashboard returns ES5 test page.
    let req_dash =
        format!("GET /dashboard HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    let (_, dash_resp) = https_raw_request(port, Arc::clone(&trusted), &req_dash).await;
    assert!(dash_resp.starts_with("HTTP/1.1 200 OK"), "dash={dash_resp}");
    assert!(dash_resp.contains("XMLHttpRequest"));
    assert!(dash_resp.contains("/api/v1/ws"));

    // 3. Wrong Host header is rejected with 403 FORBIDDEN.
    let req_bad_host =
        "GET /api/v1/health HTTP/1.1\r\nHost: evil.example:8765\r\nConnection: close\r\n\r\n";
    let (_, bad_host_resp) = https_raw_request(port, Arc::clone(&trusted), req_bad_host).await;
    assert!(
        bad_host_resp.starts_with("HTTP/1.1 403 Forbidden"),
        "bad_host={bad_host_resp}"
    );
    assert!(bad_host_resp.contains("FORBIDDEN"));

    // 4. Unknown route returns JSON 404 NOT_FOUND.
    let req_404 = format!(
        "GET /api/v1/does-not-exist HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let (_, resp_404) = https_raw_request(port, Arc::clone(&trusted), &req_404).await;
    assert!(
        resp_404.starts_with("HTTP/1.1 404 Not Found"),
        "404={resp_404}"
    );
    assert!(resp_404.contains("NOT_FOUND"));

    // 5. Untrusted CA is rejected at TLS handshake.
    let untrusted = build_untrusted_client_config();
    let tcp = TcpStream::connect(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)))
        .await
        .expect("tcp");
    let connector = TlsConnector::from(untrusted);
    let server_name = ServerName::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST).into());
    assert!(
        connector.connect(server_name, tcp).await.is_err(),
        "untrusted client must fail TLS certificate verification"
    );

    manager.stop().await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn wss_origin_validation_json_heartbeat_idle_timeout_and_size_limit() {
    let dir = unique_temp_dir("wss");
    let certs_dir = dir.join("certs");
    let limits = ServerLimits {
        max_concurrent_connections: 16,
        tls_handshake_timeout: Duration::from_secs(5),
        ws_idle_timeout: Duration::from_millis(300),
    };
    let manager = ServerManager::with_limits(certs_dir.clone(), 0, "lo-test".to_string(), limits);

    let snapshot = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snapshot.configured_port;
    let trusted = build_trusted_client_config(&certs_dir.join(pki::CA_CERT_FILE));

    // 1. Missing Origin rejected with HTTP 403.
    let tls = connect_tls_localhost(port, Arc::clone(&trusted)).await;
    let req_no_origin = format!("wss://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    let res = client_async(req_no_origin, tls).await;
    assert!(res.is_err(), "missing Origin must be rejected");

    // 2. Wrong Origin rejected with HTTP 403.
    let tls = connect_tls_localhost(port, Arc::clone(&trusted)).await;
    let mut req_bad_origin = format!("wss://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    req_bad_origin
        .headers_mut()
        .insert("Origin", HeaderValue::from_static("https://evil.example"));
    let res = client_async(req_bad_origin, tls).await;
    assert!(res.is_err(), "wrong Origin must be rejected");

    // 3. Valid Origin upgrades, handles JSON ping -> pong, rejects unsupported messages,
    //    and closes cleanly after idle timeout.
    let tls = connect_tls_localhost(port, Arc::clone(&trusted)).await;
    let mut req_ok = format!("wss://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    req_ok.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("https://127.0.0.1:{port}")).expect("origin header"),
    );

    let (mut ws, _) = client_async(req_ok, tls).await.expect("wss connect");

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
    let tls = connect_tls_localhost(port, Arc::clone(&trusted)).await;
    let mut req_big = format!("wss://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    req_big.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("https://127.0.0.1:{port}")).expect("origin header"),
    );
    let (mut ws_big, _) = client_async(req_big, tls).await.expect("wss connect big");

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
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn tls_handshake_timeout_and_semaphore_connection_limit_enforced() {
    let dir = unique_temp_dir("limits");
    let certs_dir = dir.join("certs");
    let limits = ServerLimits {
        max_concurrent_connections: 2,
        tls_handshake_timeout: Duration::from_millis(250),
        ws_idle_timeout: Duration::from_secs(10),
    };
    let manager = ServerManager::with_limits(certs_dir.clone(), 0, "lo-test".to_string(), limits);

    let snapshot = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snapshot.configured_port;
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));

    // Occupy both permits with stalled raw TCP connections (no TLS ClientHello).
    let mut c1 = TcpStream::connect(addr).await.expect("c1");
    let mut c2 = TcpStream::connect(addr).await.expect("c2");
    tokio::time::sleep(Duration::from_millis(40)).await;

    // 3rd connection must be dropped immediately before TLS handshake.
    let mut c3 = TcpStream::connect(addr).await.expect("c3");
    let mut buf = [0u8; 16];
    let n3 = tokio::time::timeout(Duration::from_millis(120), c3.read(&mut buf))
        .await
        .expect("3rd conn dropped promptly before handshake timeout");
    assert!(
        matches!(n3, Ok(0) | Err(_)),
        "3rd connection beyond semaphore limit should be closed, got {n3:?}"
    );

    // The 2 stalled handshakes must time out and be closed after ~250ms.
    let n1 = tokio::time::timeout(Duration::from_secs(2), c1.read(&mut buf))
        .await
        .expect("c1 handshake timeout");
    let n2 = tokio::time::timeout(Duration::from_secs(2), c2.read(&mut buf))
        .await
        .expect("c2 handshake timeout");
    assert!(matches!(n1, Ok(0) | Err(_)));
    assert!(matches!(n2, Ok(0) | Err(_)));

    manager.stop().await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn bind_conflict_zero_address_and_multi_interface_selection_rules() {
    let dir = unique_temp_dir("bind-rules");
    let certs_dir = dir.join("certs");
    let manager = ServerManager::new(certs_dir.clone(), 8765, "auto".to_string());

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

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn graceful_shutdown_closes_ws_releases_port_and_runs_before_sqlite_wal_checkpoint() {
    let dir = unique_temp_dir("shutdown-order");
    let certs_dir = dir.join("certs");
    let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));
    let lifecycle = Arc::new(LifecycleCoordinator::new());
    let manager = Arc::new(ServerManager::new(
        certs_dir.clone(),
        0,
        "lo-test".to_string(),
    ));

    let snapshot = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snapshot.configured_port;
    let trusted = build_trusted_client_config(&certs_dir.join(pki::CA_CERT_FILE));

    // Open an active WSS connection.
    let tls = connect_tls_localhost(port, trusted).await;
    let mut req = format!("wss://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("https://127.0.0.1:{port}")).expect("origin"),
    );
    let (mut ws, _) = client_async(req, tls).await.expect("wss connect");

    // Repeated shutdown trigger must be idempotent (only first wins).
    assert!(lifecycle.try_begin_shutdown());
    assert!(!lifecycle.try_begin_shutdown());

    let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));

    // 1. Stop server first (releases port & closes WS).
    manager.stop().await;
    order.lock().expect("lock").push("server_stopped");

    // Active WSS client must receive Close frame.
    let ws_close = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("ws close on shutdown");
    assert!(
        matches!(ws_close, Some(Ok(WsMessage::Close(_))) | None),
        "expected Close frame on shutdown, got {ws_close:?}"
    );

    // Port must already be released immediately after stop().await.
    let rebound =
        TcpListener::bind(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))).await;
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
