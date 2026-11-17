//! Phase 5 integration tests: Central MonitoringService single-sampling,
//! category filtering, Viewer/Controller access, unauthenticated rejection,
//! multi-client shared broadcast, slow-client non-blocking behavior, and
//! clean collector shutdown.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::TcpStream;
use tokio_tungstenite::client_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_util::sync::CancellationToken;

use mintdeck_lib::database::connection::DATABASE_FILE_NAME;
use mintdeck_lib::database::Database;
use mintdeck_lib::devices::DevicePairingService;
use mintdeck_lib::monitoring::MonitoringService;
use mintdeck_lib::security::auth::{pepper_path_for_db, HostPepper, RemoteRole};
use mintdeck_lib::server::{ServerLimits, ServerManager};

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "mintdeck-p5-{label}-{}-{nanos}",
        std::process::id()
    ))
}

async fn connect_ws(port: u16) -> tokio_tungstenite::WebSocketStream<TcpStream> {
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let tcp = TcpStream::connect(addr).await.expect("tcp");
    let mut req = format!("ws://127.0.0.1:{port}/api/v1/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "Origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{port}")).expect("origin"),
    );
    let (ws, _) = client_async(req, tcp).await.expect("ws connect");
    ws
}

#[tokio::test]
async fn central_collector_broadcasts_filtered_categories_to_viewer_and_controller_and_blocks_unauth(
) {
    let dir = unique_temp_dir("monitoring-ws");
    let db_path = dir.join(DATABASE_FILE_NAME);
    let db = Arc::new(Database::initialize_at(db_path.clone()).expect("init db"));
    let pepper = HostPepper::load_or_create_at(&pepper_path_for_db(&db_path)).expect("pepper");
    let pairing = Arc::new(DevicePairingService::new(Arc::clone(&db), pepper).expect("pairing"));
    let monitoring = Arc::new(MonitoringService::new());

    let mon_shutdown = CancellationToken::new();
    monitoring
        .start(Duration::from_millis(80), mon_shutdown.clone())
        .await;
    assert!(monitoring.is_running());

    // Pair a Viewer and a Controller.
    let v_req = pairing
        .create_pairing_request("dev_mon_v1", "Viewer", "secret_viewer_0123456789", "test")
        .expect("v req");
    pairing
        .approve_pairing(&v_req.request_id, RemoteRole::Viewer)
        .expect("approve v");
    let v_token = pairing
        .claim_pairing(&v_req.request_id, "secret_viewer_0123456789")
        .expect("claim v")
        .token;

    let c_req = pairing
        .create_pairing_request(
            "dev_mon_c1",
            "Controller",
            "secret_controller_012345",
            "test",
        )
        .expect("c req");
    pairing
        .approve_pairing(&c_req.request_id, RemoteRole::Controller)
        .expect("approve c");
    let c_token = pairing
        .claim_pairing(&c_req.request_id, "secret_controller_012345")
        .expect("claim c")
        .token;

    let manager = ServerManager::with_services(
        0,
        "lo-test".to_string(),
        ServerLimits::default(),
        Some(Arc::clone(&pairing)),
        Some(Arc::clone(&monitoring)),
    );
    let snap = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snap.configured_port;

    // 1. Unauthenticated client CANNOT subscribe to monitoring.
    let mut ws_unauth = connect_ws(port).await;
    ws_unauth
        .send(WsMessage::Text(
            r#"{"type":"monitoring.subscribe","categories":["cpu"]}"#.into(),
        ))
        .await
        .expect("send");
    let resp = ws_unauth
        .next()
        .await
        .expect("resp")
        .expect("ok")
        .into_text()
        .expect("txt");
    assert!(resp.contains("UNAUTHORIZED"), "resp={resp}");
    drop(ws_unauth);

    // 2. Viewer subscribes ONLY to ["cpu", "memory"] -> must NOT receive processes/gpu.
    let mut ws_viewer = connect_ws(port).await;
    ws_viewer
        .send(WsMessage::Text(
            format!(r#"{{"type":"auth","token":"{v_token}","device_id":"dev_mon_v1"}}"#).into(),
        ))
        .await
        .expect("auth v");
    let _ = ws_viewer.next().await.expect("auth.ok").expect("ok");

    // Invalid category must return BAD_REQUEST.
    ws_viewer
        .send(WsMessage::Text(
            r#"{"type":"monitoring.subscribe","categories":["invalid_cat"]}"#.into(),
        ))
        .await
        .expect("bad cat");
    let bad_resp = ws_viewer
        .next()
        .await
        .expect("bad")
        .expect("ok")
        .into_text()
        .expect("txt");
    assert!(bad_resp.contains("BAD_REQUEST"), "bad_resp={bad_resp}");

    ws_viewer
        .send(WsMessage::Text(
            r#"{"type":"monitoring.subscribe","categories":["cpu","memory"]}"#.into(),
        ))
        .await
        .expect("sub v");
    let sub_ack = ws_viewer
        .next()
        .await
        .expect("ack")
        .expect("ok")
        .into_text()
        .expect("txt");
    assert!(sub_ack.contains("monitoring.subscription"));

    let snapshot_txt = ws_viewer
        .next()
        .await
        .expect("snap")
        .expect("ok")
        .into_text()
        .expect("txt");
    let snapshot_json: Value = serde_json::from_str(&snapshot_txt).expect("json");
    assert_eq!(snapshot_json["type"], "monitoring.snapshot");
    assert!(snapshot_json["data"]["cpu"].is_object());
    assert!(snapshot_json["data"]["memory"].is_object());
    assert!(snapshot_json["data"]["processes"].is_null());
    assert!(snapshot_json["data"]["gpus"].is_null());

    // 3. Controller also receives live updates from the SAME central collector.
    let mut ws_ctrl = connect_ws(port).await;
    ws_ctrl
        .send(WsMessage::Text(
            format!(r#"{{"type":"auth","token":"{c_token}","device_id":"dev_mon_c1"}}"#).into(),
        ))
        .await
        .expect("auth c");
    let _ = ws_ctrl.next().await.expect("auth.ok").expect("ok");
    ws_ctrl
        .send(WsMessage::Text(
            r#"{"type":"monitoring.subscribe","categories":["cpu"]}"#.into(),
        ))
        .await
        .expect("sub c");
    let _ = ws_ctrl.next().await; // subscription ack
    let _ = ws_ctrl.next().await; // snapshot

    let update_txt = tokio::time::timeout(Duration::from_secs(2), ws_ctrl.next())
        .await
        .expect("update before timeout")
        .expect("update frame")
        .expect("ok")
        .into_text()
        .expect("txt");
    assert!(update_txt.contains("monitoring.update"), "upd={update_txt}");

    // 4. Slow subscriber (never reading) does not block central collector sampling.
    let _slow_rx = monitoring.subscribe();
    let before = monitoring.sample_count();
    tokio::time::sleep(Duration::from_millis(250)).await;
    let after = monitoring.sample_count();
    assert!(
        after > before,
        "central collector must keep sampling despite slow subscriber"
    );

    // 5. Shutdown stops monitoring collector cleanly.
    mon_shutdown.cancel();
    monitoring.wait_stopped().await;
    assert!(!monitoring.is_running());

    manager.stop().await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn ws_monitoring_update_sends_only_changed_categories() {
    let dir = unique_temp_dir("monitoring-delta");
    let db_path = dir.join(DATABASE_FILE_NAME);
    let db = Arc::new(Database::initialize_at(db_path.clone()).expect("init db"));
    let pepper = HostPepper::load_or_create_at(&pepper_path_for_db(&db_path)).expect("pepper");
    let pairing = Arc::new(DevicePairingService::new(Arc::clone(&db), pepper).expect("pairing"));
    let monitoring = Arc::new(MonitoringService::new());

    // Start disabled first to verify `monitoring_enabled = false` does not run collector.
    let token = CancellationToken::new();
    assert!(
        !monitoring
            .start_if_enabled(false, Duration::from_millis(80), token.clone())
            .await
    );
    assert!(!monitoring.is_running());

    // Now start enabled so ticks run.
    assert!(
        monitoring
            .start_if_enabled(true, Duration::from_millis(100), token.clone())
            .await
    );

    let req = pairing
        .create_pairing_request("dev_delta_v1", "Viewer", "secret_delta_0123456789", "test")
        .expect("req");
    pairing
        .approve_pairing(&req.request_id, RemoteRole::Viewer)
        .expect("approve");
    let v_token = pairing
        .claim_pairing(&req.request_id, "secret_delta_0123456789")
        .expect("claim")
        .token;

    let manager = ServerManager::with_services(
        0,
        "lo-test".to_string(),
        ServerLimits::default(),
        Some(Arc::clone(&pairing)),
        Some(Arc::clone(&monitoring)),
    );
    let snap = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snap.configured_port;

    let mut ws = connect_ws(port).await;
    ws.send(WsMessage::Text(
        format!(r#"{{"type":"auth","token":"{v_token}","device_id":"dev_delta_v1"}}"#).into(),
    ))
    .await
    .expect("auth");
    let _ = ws.next().await.expect("auth.ok").expect("ok");

    // Wait for first live tick so baseline and live collector_running settle, then subscribe
    // to categories including `processes` (which only refreshes every 2 ticks).
    tokio::time::sleep(Duration::from_millis(150)).await;
    ws.send(WsMessage::Text(
        r#"{"type":"monitoring.subscribe","categories":["cpu","memory","processes"]}"#.into(),
    ))
    .await
    .expect("sub");
    let _ = ws.next().await; // subscription ack
    let snap_txt = ws
        .next()
        .await
        .expect("snap")
        .expect("ok")
        .into_text()
        .expect("txt");
    let snap_json: Value = serde_json::from_str(&snap_txt).expect("json");
    assert_eq!(snap_json["type"], "monitoring.snapshot");
    assert!(snap_json["data"]["cpu"].is_object());
    assert!(snap_json["data"]["memory"].is_object());
    assert!(snap_json["data"]["processes"].is_array());

    // On odd ticks `processes` is cached and unchanged, so at least one of the next few
    // `monitoring.update` frames must omit `processes` (and only include changed fields).
    let mut saw_omitted_processes = false;
    for _ in 0..6 {
        let frame = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("frame timeout")
            .expect("frame")
            .expect("ok")
            .into_text()
            .expect("txt");
        let parsed: Value = serde_json::from_str(&frame).expect("json");
        assert_eq!(parsed["type"], "monitoring.update");
        if parsed["data"].get("processes").is_none() {
            saw_omitted_processes = true;
            break;
        }
    }
    assert!(
        saw_omitted_processes,
        "expected at least one monitoring.update frame to omit unchanged `processes`"
    );

    token.cancel();
    monitoring.wait_stopped().await;
    manager.stop().await;
    let _ = fs::remove_dir_all(&dir);
}
