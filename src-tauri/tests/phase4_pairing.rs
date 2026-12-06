//! Phase 4 integration tests: Local QR generation, device pairing protocol,
//! one-time claim_secret, Viewer/Controller roles, Admin rejection, expiry,
//! replay protection, HMAC-only storage, immediate WS revocation, shutdown
//! pending-request invalidation, and cross-device token rejection.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::client_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use mintdeck_lib::app::AppState;
use mintdeck_lib::database::connection::DATABASE_FILE_NAME;
use mintdeck_lib::database::repositories::devices_repository;
use mintdeck_lib::database::Database;
use mintdeck_lib::devices::DevicePairingService;
use mintdeck_lib::security::auth::{pepper_path_for_db, HostPepper, RemoteRole};
use mintdeck_lib::security::qr;
use mintdeck_lib::server::{ServerLimits, ServerManager, ServerStatus};

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "mintdeck-p4-{label}-{}-{nanos}",
        std::process::id()
    ))
}

async fn http_request(
    port: u16,
    method: &str,
    path: &str,
    auth_header: Option<&str>,
    body: Option<&str>,
) -> (u16, String) {
    let mut tcp = TcpStream::connect(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)))
        .await
        .expect("connect tcp");

    let body_str = body.unwrap_or("");
    let mut raw = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    if let Some(auth) = auth_header {
        raw.push_str(&format!("Authorization: {auth}\r\n"));
    }
    if body.is_some() {
        raw.push_str("Content-Type: application/json\r\n");
        raw.push_str(&format!("Content-Length: {}\r\n", body_str.len()));
    }
    raw.push_str("Connection: close\r\n\r\n");
    raw.push_str(body_str);

    tcp.write_all(raw.as_bytes()).await.expect("write");
    tcp.flush().await.expect("flush");

    let mut resp = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), tcp.read_to_end(&mut resp)).await;
    let text = String::from_utf8_lossy(&resp).to_string();
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let body_out = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body_out)
}

#[tokio::test]
async fn qr_code_reflects_running_server_only_and_updates_when_address_changes() {
    let dir = unique_temp_dir("qr");
    let state = AppState::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init state");

    // Server stopped -> QR must be unavailable.
    let qr_stopped = state.connection_qr().expect("qr stopped");
    assert!(!qr_stopped.available);
    assert!(qr_stopped.qr_svg.is_none());

    // Start server on port 0 -> QR must be generated for exact URL.
    let snap1 = state
        .server()
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start 1");
    assert_eq!(snap1.status, ServerStatus::Running);
    let qr1 = state.connection_qr().expect("qr running 1");
    assert!(qr1.available);
    let url1 = qr1.dashboard_url.clone().expect("url1");
    assert_eq!(
        url1,
        format!("http://127.0.0.1:{}/dashboard", snap1.configured_port)
    );
    assert!(qr1.qr_svg.as_deref().unwrap_or("").contains("<svg"));

    // Restart on a different ephemeral port -> URL and QR SVG both update.
    let snap2 = state
        .server()
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start 2");
    let qr2 = state.connection_qr().expect("qr running 2");
    assert!(qr2.available);
    let url2 = qr2.dashboard_url.clone().expect("url2");
    assert_eq!(
        url2,
        format!("http://127.0.0.1:{}/dashboard", snap2.configured_port)
    );
    if snap1.configured_port != snap2.configured_port {
        assert_ne!(qr1.qr_svg, qr2.qr_svg);
    }

    // QR generator must reject URLs containing tokens or query params.
    assert!(qr::generate_dashboard_qr_svg("http://127.0.0.1:8765/dashboard?token=leak").is_err());

    state.server().stop().await;
    let qr_after_stop = state.connection_qr().expect("qr after stop");
    assert!(!qr_after_stop.available);
    assert!(qr_after_stop.qr_svg.is_none());

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn full_pairing_claim_roles_replay_no_plaintext_ws_auth_and_revocation() {
    let dir = unique_temp_dir("full-flow");
    let db_path = dir.join(DATABASE_FILE_NAME);
    let db = Arc::new(Database::initialize_at(db_path.clone()).expect("init db"));
    let pepper = HostPepper::load_or_create_at(&pepper_path_for_db(&db_path)).expect("pepper");
    let pairing = Arc::new(DevicePairingService::new(Arc::clone(&db), pepper).expect("pairing"));
    let manager = ServerManager::with_limits_and_pairing(
        0,
        "lo-test".to_string(),
        ServerLimits::default(),
        Some(Arc::clone(&pairing)),
    );

    let snap = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snap.configured_port;

    // 1. Remote device creates pairing request.
    let claim_secret = "0123456789abcdef0123456789abcdef";
    let (status, body) = http_request(
        port,
        "POST",
        "/api/v1/pairing/request",
        None,
        Some(&format!(
            r#"{{"device_id":"dev_viewer_01","device_name":"Test Phone","claim_secret":"{claim_secret}"}}"#
        )),
    )
    .await;
    assert_eq!(status, 201, "body={body}");
    let created: Value = serde_json::from_str(&body).expect("json");
    let req_id = created["request_id"]
        .as_str()
        .expect("request_id")
        .to_string();

    // 2. Claim before local desktop approval MUST fail.
    let (st_unapproved, _) = http_request(
        port,
        "POST",
        "/api/v1/pairing/claim",
        None,
        Some(&format!(
            r#"{{"request_id":"{req_id}","claim_secret":"{claim_secret}"}}"#
        )),
    )
    .await;
    assert_eq!(st_unapproved, 403);

    // 3. Remote Admin role cannot be parsed/assigned.
    assert!(RemoteRole::parse_strict("admin").is_err());

    // 4. Local desktop approves as Viewer.
    pairing
        .approve_pairing(&req_id, RemoteRole::Viewer)
        .expect("approve viewer");

    // 5. One-time claim delivers token once.
    let (st_claim, claim_body) = http_request(
        port,
        "POST",
        "/api/v1/pairing/claim",
        None,
        Some(&format!(
            r#"{{"request_id":"{req_id}","claim_secret":"{claim_secret}"}}"#
        )),
    )
    .await;
    assert_eq!(st_claim, 200, "claim={claim_body}");
    let claimed: Value = serde_json::from_str(&claim_body).expect("claim json");
    assert_eq!(claimed["role"], "viewer");
    let token = claimed["token"].as_str().expect("token").to_string();
    let (_, secret_part) = token.split_once('.').expect("cred.secret");

    // 6. Replay claim MUST fail and be audited.
    let (st_replay, _) = http_request(
        port,
        "POST",
        "/api/v1/pairing/claim",
        None,
        Some(&format!(
            r#"{{"request_id":"{req_id}","claim_secret":"{claim_secret}"}}"#
        )),
    )
    .await;
    assert_eq!(st_replay, 403);
    let replay_audits = db
        .with_connection(|c| {
            devices_repository::count_audit_logs_by_event(c, "pairing.claim_replay")
        })
        .expect("audit count");
    assert!(replay_audits >= 1);

    // 7. Plaintext secret MUST NOT appear anywhere in SQLite `device_credentials`.
    let stored_hmac: String = db
        .with_connection(|c| {
            c.query_row(
                "SELECT secret_hmac FROM device_credentials WHERE device_id = 'dev_viewer_01'",
                [],
                |row| row.get(0),
            )
            .map_err(|e| mintdeck_lib::error::AppError::Database(e.to_string()))
        })
        .expect("stored hmac");
    assert_ne!(stored_hmac, secret_part);
    assert!(!stored_hmac.contains(secret_part));

    // 8. Valid Bearer token works on /api/v1/auth/me; invalid token fails with 401.
    let (st_me, me_body) = http_request(
        port,
        "GET",
        "/api/v1/auth/me",
        Some(&format!("Bearer {token}")),
        None,
    )
    .await;
    assert_eq!(st_me, 200, "me={me_body}");
    let (st_bad, _) = http_request(
        port,
        "GET",
        "/api/v1/auth/me",
        Some("Bearer cred_fake.00000000000000000000000000000000"),
        None,
    )
    .await;
    assert_eq!(st_bad, 401);

    // 9. WebSocket: unauthenticated protected command rejected; wrong device_id rejected;
    //    valid auth succeeds; revoking device immediately closes active WS session.
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let tcp = TcpStream::connect(addr).await.expect("tcp");
    let mut ws_req = format!("ws://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    ws_req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{port}")).expect("origin"),
    );
    let (mut ws, _) = client_async(ws_req, tcp).await.expect("ws connect");

    // Protected message before auth -> UNAUTHORIZED.
    ws.send(WsMessage::Text(r#"{"type":"action.execute"}"#.into()))
        .await
        .expect("send");
    let unauth_resp = ws
        .next()
        .await
        .expect("msg")
        .expect("ok")
        .into_text()
        .expect("txt");
    assert!(unauth_resp.contains("UNAUTHORIZED"), "resp={unauth_resp}");

    // Authenticate with valid token + matching device_id.
    ws.send(WsMessage::Text(
        format!(r#"{{"type":"auth","token":"{token}","device_id":"dev_viewer_01"}}"#).into(),
    ))
    .await
    .expect("send auth");
    let auth_ok = ws
        .next()
        .await
        .expect("msg")
        .expect("ok")
        .into_text()
        .expect("txt");
    assert!(
        auth_ok.contains("\"type\":\"auth.ok\""),
        "auth_ok={auth_ok}"
    );
    assert!(auth_ok.contains("\"role\":\"viewer\""));

    // Cross-device token usage MUST be rejected.
    assert!(pairing
        .authenticate_token(&token, Some("dev_other_99"))
        .is_err());

    // Revoke device -> active WS session MUST close immediately & token MUST fail.
    assert!(pairing.revoke_device("dev_viewer_01").expect("revoke"));
    let close_msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("close on revoke");
    assert!(matches!(close_msg, Some(Ok(WsMessage::Close(_))) | None));
    assert!(pairing.authenticate_token(&token, None).is_err());

    // 10. Controller role assignment works cleanly.
    let ctrl_req = pairing
        .create_pairing_request(
            "dev_ctrl_02",
            "Tablet",
            "fedcba9876543210fedcba9876543210",
            "iPad",
        )
        .expect("ctrl req");
    pairing
        .approve_pairing(&ctrl_req.request_id, RemoteRole::Controller)
        .expect("approve controller");
    let ctrl_claim = pairing
        .claim_pairing(&ctrl_req.request_id, "fedcba9876543210fedcba9876543210")
        .expect("claim ctrl");
    assert_eq!(ctrl_claim.role, RemoteRole::Controller);

    manager.stop().await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn rejected_expired_and_shutdown_invalidated_pairing_requests_cannot_be_claimed() {
    let dir = unique_temp_dir("reject-expire-shutdown");
    let db_path = dir.join(DATABASE_FILE_NAME);
    let db = Arc::new(Database::initialize_at(db_path.clone()).expect("init db"));
    let pepper = HostPepper::load_or_create_at(&pepper_path_for_db(&db_path)).expect("pepper");
    let pairing =
        DevicePairingService::with_ttl(Arc::clone(&db), pepper, Duration::from_millis(80))
            .expect("pairing");

    // 1. Rejected request cannot be claimed.
    let rej = pairing
        .create_pairing_request("dev_rej_01", "Rejected", "secret_rejected_123456", "test")
        .expect("create rej");
    pairing.reject_pairing(&rej.request_id).expect("reject");
    assert!(pairing
        .claim_pairing(&rej.request_id, "secret_rejected_123456")
        .is_err());

    // 2. Expired request cannot be approved or claimed.
    let exp = pairing
        .create_pairing_request("dev_exp_01", "Expired", "secret_expired_123456", "test")
        .expect("create exp");
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(pairing
        .approve_pairing(&exp.request_id, RemoteRole::Viewer)
        .is_err());
    assert!(pairing
        .claim_pairing(&exp.request_id, "secret_expired_123456")
        .is_err());

    // 3. Pending request invalidated on shutdown + audit logged.
    let shut = pairing
        .create_pairing_request(
            "dev_shut_01",
            "PendingShut",
            "secret_shutdown_123456",
            "test",
        )
        .expect("create shut");
    let invalidated = pairing.invalidate_pending_on_shutdown();
    assert_eq!(invalidated, 1);
    assert!(pairing
        .claim_pairing(&shut.request_id, "secret_shutdown_123456")
        .is_err());
    let shut_audits = db
        .with_connection(|c| {
            devices_repository::count_audit_logs_by_event(c, "pairing.cancelled_shutdown")
        })
        .expect("audit");
    assert_eq!(shut_audits, 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn duplicate_pending_pairing_request_reuses_existing_entry_and_refreshes_ttl() {
    let dir = std::env::temp_dir().join("mintdeck_p4_dedup");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    let db_path = dir.join(DATABASE_FILE_NAME);
    let db = Arc::new(Database::initialize_at(db_path.clone()).expect("db init"));
    let pepper = HostPepper::load_or_create_at(&pepper_path_for_db(&db_path)).expect("pepper");
    let pairing = DevicePairingService::new(Arc::clone(&db), pepper).expect("pairing");

    let first = pairing
        .create_pairing_request("dev_dedup_01", "Phone", "secret_first_0123456789", "ua-1")
        .expect("first");
    let second = pairing
        .create_pairing_request("dev_dedup_01", "Phone", "secret_second_0123456789", "ua-1")
        .expect("second");

    assert_eq!(first.request_id, second.request_id);
    assert_eq!(pairing.list_pending_pairings().expect("pending").len(), 1);

    pairing
        .approve_pairing(&first.request_id, RemoteRole::Controller)
        .expect("approve");
    let claimed = pairing
        .claim_pairing(&first.request_id, "secret_second_0123456789")
        .expect("claim with refreshed secret");
    assert_eq!(claimed.role, RemoteRole::Controller);

    let _ = fs::remove_dir_all(&dir);
}
