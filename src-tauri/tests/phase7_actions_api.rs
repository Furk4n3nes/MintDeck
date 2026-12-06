//! Phase 7.3 integration tests: Dashboard & Action REST/WS endpoints,
//! RBAC (`Viewer` vs `Controller`), idempotency, forbidden remote approval,
//! cross-device `action.cancel`, local approval execution (`MockBackend`),
//! and device-specific dashboard profile override precedence.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::client_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use mintdeck_lib::actions::{
    ActionEngine, ActionExecutorBackend, CommandOutput, PendingConfirmationRegistry, SessionType,
};
use mintdeck_lib::database::connection::DATABASE_FILE_NAME;
use mintdeck_lib::database::repositories::dashboards_repository::{
    ensure_default_dashboard, ensure_device_profile, find_action_by_id,
    resolve_dashboard_by_id_for_device, upsert_button_with_action, SaveButtonInput,
};
use mintdeck_lib::database::repositories::devices_repository::count_audit_logs_by_event;
use mintdeck_lib::database::Database;
use mintdeck_lib::devices::DevicePairingService;
use mintdeck_lib::error::AppResult;
use mintdeck_lib::monitoring::MonitoringService;
use mintdeck_lib::security::auth::{pepper_path_for_db, HostPepper, RemoteRole};
use mintdeck_lib::server::{ServerLimits, ServerManager};

struct MockActionBackend {
    calls: AtomicUsize,
}

impl MockActionBackend {
    fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
        }
    }
}

impl ActionExecutorBackend for MockActionBackend {
    fn run_command(
        &self,
        program: &str,
        args: &[String],
        _timeout: Duration,
        _max_output_bytes: usize,
    ) -> AppResult<CommandOutput> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(CommandOutput {
            exit_code: 0,
            stdout: format!("mock:{program}:{}", args.join(" ")),
            stderr: String::new(),
            truncated: false,
        })
    }

    fn detect_session_type(&self) -> SessionType {
        SessionType::X11
    }

    fn http_request(
        &self,
        method: &str,
        url: &str,
        _timeout: Duration,
        _max_response_bytes: usize,
    ) -> AppResult<CommandOutput> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(CommandOutput {
            exit_code: 0,
            stdout: format!("{method} {url}"),
            stderr: String::new(),
            truncated: false,
        })
    }
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "mintdeck-p7-api-{label}-{}-{nanos}",
        std::process::id()
    ))
}

async fn send_http(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&str>,
) -> (u16, Value) {
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect(addr).await.expect("tcp");
    let auth_hdr = match bearer {
        Some(t) => format!("Authorization: Bearer {t}\r\n"),
        None => String::new(),
    };
    let payload = body.unwrap_or("");
    let content_hdrs = if body.is_some() {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        )
    } else {
        String::new()
    };
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth_hdr}{content_hdrs}Connection: close\r\n\r\n{payload}"
    );
    stream.write_all(req.as_bytes()).await.expect("write");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read");
    let text = String::from_utf8_lossy(&raw);
    let (head, resp_body) = text.split_once("\r\n\r\n").expect("split");
    let code: u16 = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let json: Value = serde_json::from_str(resp_body.trim()).unwrap_or(Value::Null);
    (code, json)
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
async fn phase7_dashboards_actions_rbac_idempotency_confirmation_and_override() {
    let dir = unique_temp_dir("e2e");
    let db_path = dir.join(DATABASE_FILE_NAME);
    let db = Arc::new(Database::initialize_at(db_path.clone()).expect("init db"));
    let pepper = HostPepper::load_or_create_at(&pepper_path_for_db(&db_path)).expect("pepper");
    let pairing = Arc::new(DevicePairingService::new(Arc::clone(&db), pepper).expect("pairing"));
    let monitoring = Arc::new(MonitoringService::new());
    let confirmations = Arc::new(PendingConfirmationRegistry::new(Arc::clone(&db)));
    let backend = Arc::new(MockActionBackend::new());
    let engine = Arc::new(ActionEngine::new(
        Arc::clone(&db),
        Arc::clone(&confirmations),
        Arc::clone(&backend) as Arc<dyn ActionExecutorBackend>,
    ));

    // Pair Viewer, Controller 1, and Controller 2.
    let v_req = pairing
        .create_pairing_request("dev_p7_v1", "Viewer", "secret_p7_v1_0123456789", "test")
        .unwrap();
    pairing
        .approve_pairing(&v_req.request_id, RemoteRole::Viewer)
        .unwrap();
    let v_token = pairing
        .claim_pairing(&v_req.request_id, "secret_p7_v1_0123456789")
        .unwrap()
        .token;

    let c1_req = pairing
        .create_pairing_request(
            "dev_p7_c1",
            "Controller1",
            "secret_p7_c1_0123456789",
            "test",
        )
        .unwrap();
    pairing
        .approve_pairing(&c1_req.request_id, RemoteRole::Controller)
        .unwrap();
    let c1_token = pairing
        .claim_pairing(&c1_req.request_id, "secret_p7_c1_0123456789")
        .unwrap()
        .token;

    let c2_req = pairing
        .create_pairing_request(
            "dev_p7_c2",
            "Controller2",
            "secret_p7_c2_0123456789",
            "test",
        )
        .unwrap();
    pairing
        .approve_pairing(&c2_req.request_id, RemoteRole::Controller)
        .unwrap();
    let c2_token = pairing
        .claim_pairing(&c2_req.request_id, "secret_p7_c2_0123456789")
        .unwrap()
        .token;

    // Seed default dashboard + dangerous shutdown button + device override for dev_p7_c2.
    let (dash_id, mute_btn_id, shutdown_action_id) = db
        .with_connection(|c| {
            let did = ensure_default_dashboard(c, 1_000)?;
            let shared_prof: String = c
                .query_row(
                    "SELECT id FROM dashboard_profiles WHERE dashboard_id = ?1 AND profile_type = 'shared'",
                    rusqlite::params![did],
                    |r| r.get(0),
                )
                .unwrap();
            let shut_btn = upsert_button_with_action(
                c,
                &shared_prof,
                &SaveButtonInput {
                    id: None,
                    title: "Shutdown PC".to_string(),
                    icon_type: "builtin".to_string(),
                    icon_value: Some("power".to_string()),
                    background_color: Some("#8b2222".to_string()),
                    text_color: Some("#ffffff".to_string()),
                    width_cells: 1,
                    height_cells: 1,
                    grid_x: 0,
                    grid_y: 1,
                    show_icon: true,
                    show_text: true,
                    text_size: None,
                    text_position: None,
                    border_config: None,
                    sort_order: 2,
                    action_type: "system".to_string(),
                    behavior_type: "single".to_string(),
                    configuration_json: r#"{"operation":"shutdown"}"#.to_string(),
                    requires_confirmation: false, // backend MUST enforce confirmation
                    enabled: true,
                },
                1_000,
            )?;

            // Create device-specific profile override for dev_p7_c2.
            let c2_prof = ensure_device_profile(c, &did, "dev_p7_c2", 1_000)?;
            upsert_button_with_action(
                c,
                &c2_prof,
                &SaveButtonInput {
                    id: None,
                    title: "C2 Custom Button".to_string(),
                    icon_type: "builtin".to_string(),
                    icon_value: Some("star".to_string()),
                    background_color: None,
                    text_color: None,
                    width_cells: 2,
                    height_cells: 1,
                    grid_x: 0,
                    grid_y: 0,
                    show_icon: true,
                    show_text: true,
                    text_size: None,
                    text_position: None,
                    border_config: None,
                    sort_order: 0,
                    action_type: "audio".to_string(),
                    behavior_type: "single".to_string(),
                    configuration_json: r#"{"operation":"next"}"#.to_string(),
                    requires_confirmation: false,
                    enabled: true,
                },
                1_000,
            )?;

            let mute_id: String = c
                .query_row(
                    "SELECT id FROM dashboard_buttons WHERE dashboard_profile_id = ?1 AND title = 'Mute Audio'",
                    rusqlite::params![shared_prof],
                    |r| r.get(0),
                )
                .unwrap();

            Ok((did, mute_id, shut_btn.action.unwrap().id))
        })
        .unwrap();

    let manager = ServerManager::with_action_engine(
        0,
        "lo-test".to_string(),
        ServerLimits::default(),
        Some(Arc::clone(&pairing)),
        Some(Arc::clone(&monitoring)),
        Some(Arc::clone(&db)),
        Some(Arc::clone(&engine)),
    );
    let snap = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snap.configured_port;

    // 1. Viewer can GET /dashboards/active (200), but POST /actions/execute -> 403 FORBIDDEN.
    let (st_v_dash, j_v_dash) = send_http(
        port,
        "GET",
        "/api/v1/dashboards/active",
        Some(&v_token),
        None,
    )
    .await;
    assert_eq!(st_v_dash, 200);
    assert_eq!(j_v_dash["data"]["profile_type"], "shared");

    let (st_v_exec, _) = send_http(
        port,
        "POST",
        "/api/v1/actions/execute",
        Some(&v_token),
        Some(&json!({"action_id": shutdown_action_id, "request_id": "v_req_1"}).to_string()),
    )
    .await;
    assert_eq!(st_v_exec, 403);

    // 2. Device override precedence: dev_p7_c2 gets `device` profile with "C2 Custom Button".
    let (st_c2_dash, j_c2_dash) = send_http(
        port,
        "GET",
        "/api/v1/dashboards/active",
        Some(&c2_token),
        None,
    )
    .await;
    assert_eq!(st_c2_dash, 200);
    assert_eq!(j_c2_dash["data"]["profile_type"], "device");
    assert_eq!(j_c2_dash["data"]["buttons"][0]["title"], "C2 Custom Button");

    // 3. Controller executes harmless button over REST + idempotent retry.
    let exec_path = format!("/api/v1/dashboards/{dash_id}/buttons/{mute_btn_id}/execute");
    let body = json!({"request_id": "rest_mute_1"}).to_string();
    let (st_e1, j_e1) = send_http(port, "POST", &exec_path, Some(&c1_token), Some(&body)).await;
    let (st_e2, j_e2) = send_http(port, "POST", &exec_path, Some(&c1_token), Some(&body)).await;
    assert_eq!(st_e1, 200);
    assert_eq!(st_e2, 200);
    assert_eq!(j_e1["data"]["cached"], false);
    assert_eq!(j_e2["data"]["cached"], true);
    assert_eq!(j_e1["data"]["execution_id"], j_e2["data"]["execution_id"]);
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);

    // 4. WebSocket: Controller triggers dangerous shutdown -> pending_confirmation;
    //    remote approval rejected; cross-device cancel rejected; own cancel succeeds.
    let mut ws1 = connect_ws(port).await;
    ws1.send(WsMessage::Text(
        json!({"type": "auth", "token": c1_token, "device_id": "dev_p7_c1"})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let _ = ws1.next().await; // auth.ok

    ws1.send(WsMessage::Text(
        json!({
            "type": "action.execute",
            "action_id": shutdown_action_id,
            "request_id": "ws_shut_1"
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();
    let conf_txt = ws1.next().await.unwrap().unwrap().into_text().unwrap();
    let conf_json: Value = serde_json::from_str(&conf_txt).unwrap();
    assert_eq!(conf_json["type"], "action.confirmation_required");
    let exec_id_1 = conf_json["data"]["execution_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Remote approval MUST be rejected with FORBIDDEN.
    ws1.send(WsMessage::Text(
        json!({"type": "action.confirmation", "execution_id": exec_id_1})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let forb_txt = ws1.next().await.unwrap().unwrap().into_text().unwrap();
    assert!(forb_txt.contains("FORBIDDEN"), "forb={forb_txt}");

    // Cross-device action.cancel from dev_p7_c2 -> FORBIDDEN.
    let mut ws2 = connect_ws(port).await;
    ws2.send(WsMessage::Text(
        json!({"type": "auth", "token": c2_token, "device_id": "dev_p7_c2"})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let _ = ws2.next().await; // auth.ok
    ws2.send(WsMessage::Text(
        json!({"type": "action.cancel", "execution_id": exec_id_1})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let cross_txt = ws2.next().await.unwrap().unwrap().into_text().unwrap();
    assert!(cross_txt.contains("FORBIDDEN"), "cross={cross_txt}");

    // Origin device dev_p7_c1 cancels -> action.result(cancelled); local approve can no longer run.
    ws1.send(WsMessage::Text(
        json!({"type": "action.cancel", "execution_id": exec_id_1})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let cancel_txt = ws1.next().await.unwrap().unwrap().into_text().unwrap();
    let cancel_json: Value = serde_json::from_str(&cancel_txt).unwrap();
    assert_eq!(cancel_json["type"], "action.result");
    assert_eq!(cancel_json["data"]["status"], "cancelled");
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);

    // 5. Second dangerous request -> local approve executes once via MockBackend.
    let (st_s2, j_s2) = send_http(
        port,
        "POST",
        "/api/v1/actions/execute",
        Some(&c1_token),
        Some(&json!({"action_id": shutdown_action_id, "request_id": "rest_shut_2"}).to_string()),
    )
    .await;
    assert_eq!(st_s2, 200);
    let exec_id_2 = j_s2["data"]["execution_id"].as_str().unwrap().to_string();

    let action_rec = db
        .with_connection(|c| find_action_by_id(c, &shutdown_action_id))
        .unwrap()
        .unwrap();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    engine
        .approve_and_execute(&exec_id_2, &action_rec, now_ms)
        .unwrap();
    assert_eq!(backend.calls.load(Ordering::SeqCst), 2);

    let approved_audits = db
        .with_connection(|c| count_audit_logs_by_event(c, "action_confirmation_approved"))
        .unwrap();
    assert_eq!(approved_audits, 1);

    manager.stop().await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dashboard_mutation_broadcasts_live_update_to_connected_ws_clients() {
    let dir = std::env::temp_dir().join("mintdeck_p9_ws_broadcast");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join(DATABASE_FILE_NAME);
    let db = Arc::new(Database::initialize_at(db_path.clone()).unwrap());
    let pepper = HostPepper::load_or_create_at(&pepper_path_for_db(&db_path)).unwrap();
    let pairing = Arc::new(DevicePairingService::new(Arc::clone(&db), pepper).unwrap());
    let registry = Arc::new(PendingConfirmationRegistry::new(Arc::clone(&db)));
    let backend = Arc::new(MockActionBackend::new());
    let engine = Arc::new(ActionEngine::new(Arc::clone(&db), registry, backend));
    let manager = ServerManager::with_action_engine(
        0,
        "lo-test".to_string(),
        ServerLimits {
            max_concurrent_connections: 16,
            ws_idle_timeout: Duration::from_secs(10),
        },
        Some(Arc::clone(&pairing)),
        None,
        Some(Arc::clone(&db)),
        Some(Arc::clone(&engine)),
    );
    let snap = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .unwrap();
    let port: u16 = snap
        .dashboard_url
        .as_deref()
        .unwrap()
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();

    let v_req = pairing
        .create_pairing_request(
            "dev_p9_v1",
            "Phone Viewer",
            "secret_p9_v1_0123456789",
            "test",
        )
        .unwrap();
    pairing
        .approve_pairing(&v_req.request_id, RemoteRole::Viewer)
        .unwrap();
    let viewer_tok = pairing
        .claim_pairing(&v_req.request_id, "secret_p9_v1_0123456789")
        .unwrap()
        .token;

    // Seed default dashboard and connect WS client without calling dashboard.refresh.
    let dash_id = db
        .with_connection(|c| ensure_default_dashboard(c, 1000))
        .unwrap();
    let mut ws = connect_ws(port).await;
    ws.send(WsMessage::Text(
        json!({"type": "auth", "token": viewer_tok, "device_id": "dev_p9_v1"})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let auth_txt = ws.next().await.unwrap().unwrap().into_text().unwrap();
    assert!(auth_txt.contains("auth.ok"));

    // Mutate dashboard (add a new button) and trigger broadcast_dashboard_updated.
    let shared_prof_id = db
        .with_connection(|c| resolve_dashboard_by_id_for_device(c, &dash_id, None))
        .unwrap()
        .unwrap()
        .profile_id;
    db.with_connection(|c| {
        upsert_button_with_action(
            c,
            &shared_prof_id,
            &SaveButtonInput {
                id: None,
                title: "Live Broadcast Button".to_string(),
                icon_type: "builtin".to_string(),
                icon_value: Some("⚡".to_string()),
                background_color: Some("#238636".to_string()),
                text_color: Some("#ffffff".to_string()),
                width_cells: 1,
                height_cells: 1,
                grid_x: 2,
                grid_y: 0,
                show_icon: true,
                show_text: true,
                text_size: None,
                text_position: None,
                border_config: None,
                sort_order: 2,
                action_type: "audio".to_string(),
                behavior_type: "single".to_string(),
                configuration_json: r#"{"operation":"volume_up","step_percent":5}"#.to_string(),
                requires_confirmation: false,
                enabled: true,
            },
            2000,
        )
    })
    .unwrap();

    manager.broadcast_dashboard_updated(Some(dash_id.clone()));

    let upd_txt = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("timed out waiting for dashboard.updated")
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    let upd_json: Value = serde_json::from_str(&upd_txt).unwrap();
    assert_eq!(upd_json["type"], "dashboard.updated");
    assert_eq!(upd_json["data"]["dashboard"]["id"], dash_id);
    let buttons = upd_json["data"]["buttons"].as_array().unwrap();
    assert!(
        buttons
            .iter()
            .any(|b| b["title"] == "Live Broadcast Button"),
        "expected new button in broadcast: {upd_txt}"
    );

    manager.stop().await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn http_responses_include_mandatory_security_headers() {
    let dir = std::env::temp_dir().join("mintdeck_p10_sec_headers");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join(DATABASE_FILE_NAME);
    let db = Arc::new(Database::initialize_at(db_path).unwrap());
    let manager = ServerManager::with_all_services(
        0,
        "lo-test".to_string(),
        ServerLimits::default(),
        None,
        None,
        Some(db),
    );
    let snap = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .unwrap();
    let port: u16 = snap
        .dashboard_url
        .as_deref()
        .unwrap()
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();

    let mut stream =
        TcpStream::connect(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)))
            .await
            .unwrap();
    let req = format!(
        "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).to_ascii_lowercase();

    assert!(text.contains("x-content-type-options: nosniff"), "{text}");
    assert!(text.contains("x-frame-options: deny"), "{text}");
    assert!(text.contains("referrer-policy: no-referrer"), "{text}");
    assert!(text.contains("cache-control: no-store"), "{text}");

    manager.stop().await;
    let _ = fs::remove_dir_all(&dir);
}
