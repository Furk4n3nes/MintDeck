//! Phase 6.3 integration tests: REST `/api/v1/monitoring/history` and
//! `/api/v1/monitoring/history/sources` against real SQLite + embedded HTTP server.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

use mintdeck_lib::database::connection::DATABASE_FILE_NAME;
use mintdeck_lib::database::repositories::monitoring_history_repository::{
    upsert_batch, HistoryBucketStatus, HistoryRecordInput,
};
use mintdeck_lib::database::Database;
use mintdeck_lib::devices::DevicePairingService;
use mintdeck_lib::monitoring::history::{run_retention_at, run_rollup_at};
use mintdeck_lib::monitoring::{MonitoringHistoryService, MonitoringService};
use mintdeck_lib::security::auth::{pepper_path_for_db, HostPepper, RemoteRole};
use mintdeck_lib::server::{ServerLimits, ServerManager};

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "mintdeck-p6-api-{label}-{}-{nanos}",
        std::process::id()
    ))
}

async fn send_http_get(port: u16, path_and_query: &str, bearer: Option<&str>) -> (u16, Value) {
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect(addr).await.expect("tcp connect");

    let auth_hdr = match bearer {
        Some(t) => format!("Authorization: Bearer {t}\r\n"),
        None => String::new(),
    };
    let req = format!(
        "GET {path_and_query} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth_hdr}Connection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write req");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read resp");
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").expect("http split");
    let status_line = head.lines().next().expect("status line");
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("parse status");
    let json: Value = serde_json::from_str(body.trim()).expect("json body");
    (status_code, json)
}

#[tokio::test]
async fn history_rest_endpoints_enforce_auth_validation_split_query_and_downsampling() {
    let dir = unique_temp_dir("rest");
    let db_path = dir.join(DATABASE_FILE_NAME);
    let db = Arc::new(Database::initialize_at(db_path.clone()).expect("init db"));
    let pepper = HostPepper::load_or_create_at(&pepper_path_for_db(&db_path)).expect("pepper");
    let pairing = Arc::new(DevicePairingService::new(Arc::clone(&db), pepper).expect("pairing"));
    let monitoring = Arc::new(MonitoringService::new());

    // Pair Viewer and Controller tokens.
    let v_req = pairing
        .create_pairing_request("dev_h_v1", "Viewer", "secret_hist_viewer_01234", "test")
        .expect("v req");
    pairing
        .approve_pairing(&v_req.request_id, RemoteRole::Viewer)
        .expect("approve v");
    let v_token = pairing
        .claim_pairing(&v_req.request_id, "secret_hist_viewer_01234")
        .expect("claim v")
        .token;

    let c_req = pairing
        .create_pairing_request("dev_h_c1", "Controller", "secret_hist_ctrl_0123456", "test")
        .expect("c req");
    pairing
        .approve_pairing(&c_req.request_id, RemoteRole::Controller)
        .expect("approve c");
    let c_token = pairing
        .claim_pairing(&c_req.request_id, "secret_hist_ctrl_0123456")
        .expect("claim c")
        .token;

    // Seed split-query data: >24h 60s summaries + <24h >500 10s records + disk:total source.
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let aligned_now = (now_ms / 60_000) * 60_000;
    let older_30h = aligned_now - 30 * 60 * 60 * 1_000;
    let recent_start = aligned_now - 600 * 10_000; // 600 * 10s = 6000s (<24h)

    let mut rows = Vec::with_capacity(610);
    // 5 older 60s summaries (>24h)
    for i in 0..5 {
        rows.push(HistoryRecordInput {
            metric_key: "cpu.usage".to_string(),
            source: String::new(),
            avg_value: Some(15.0 + i as f64),
            min_value: Some(10.0),
            max_value: Some(20.0),
            sample_count: 60,
            error_count: 0,
            bucket_secs: 60,
            unit: Some("%".to_string()),
            status: HistoryBucketStatus::Ok,
            recorded_at: older_30h + i * 60_000,
        });
    }
    // 600 recent 10s records (<24h) -> total 605 > 500 -> triggers downsampling
    for i in 0..600 {
        rows.push(HistoryRecordInput {
            metric_key: "cpu.usage".to_string(),
            source: String::new(),
            avg_value: Some(30.0 + (i % 10) as f64),
            min_value: Some(25.0),
            max_value: Some(45.0),
            sample_count: 10,
            error_count: 0,
            bucket_secs: 10,
            unit: Some("%".to_string()),
            status: HistoryBucketStatus::Ok,
            recorded_at: recent_start + i * 10_000,
        });
    }
    rows.push(HistoryRecordInput {
        metric_key: "disk.read_speed".to_string(),
        source: "disk:total".to_string(),
        avg_value: Some(1024.0),
        min_value: Some(512.0),
        max_value: Some(2048.0),
        sample_count: 10,
        error_count: 0,
        bucket_secs: 10,
        unit: Some("bytes/sec".to_string()),
        status: HistoryBucketStatus::Ok,
        recorded_at: recent_start,
    });
    db.with_connection(|c| upsert_batch(c, &rows)).unwrap();

    let manager = ServerManager::with_all_services(
        0,
        "lo-test".to_string(),
        ServerLimits::default(),
        Some(Arc::clone(&pairing)),
        Some(Arc::clone(&monitoring)),
        Some(Arc::clone(&db)),
    );
    let snap = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snap.configured_port;

    let from_ms = older_30h;
    let to_ms = aligned_now;

    // 1. Unauthenticated -> 401
    let (st_unauth, json_unauth) = send_http_get(
        port,
        &format!("/api/v1/monitoring/history?from={from_ms}&to={to_ms}&series=cpu.usage"),
        None,
    )
    .await;
    assert_eq!(st_unauth, 401);
    assert_eq!(json_unauth["success"], false);
    assert_eq!(json_unauth["error"]["code"], "UNAUTHORIZED");

    // 2. Viewer -> 200, split-query (60s + 10s) and downsampled <= 500
    let (st_v, json_v) = send_http_get(
        port,
        &format!("/api/v1/monitoring/history?from={from_ms}&to={to_ms}&series=cpu.usage"),
        Some(&v_token),
    )
    .await;
    assert_eq!(st_v, 200);
    assert_eq!(json_v["success"], true);
    assert_eq!(json_v["data"]["max_points_per_series"], 500);
    let s0 = &json_v["data"]["series"][0];
    assert_eq!(s0["metric_key"], "cpu.usage");
    assert_eq!(s0["downsampled"], true);
    let pts = s0["points"].as_array().unwrap();
    assert_eq!(pts.len(), 500);
    assert_eq!(pts[0]["recorded_at"], older_30h);

    // 3. Controller -> 200 with multiple series including `disk.read_speed|disk:total`
    let (st_c, json_c) = send_http_get(
        port,
        &format!(
            "/api/v1/monitoring/history?from={from_ms}&to={to_ms}&series=cpu.usage,disk.read_speed|disk:total"
        ),
        Some(&c_token),
    )
    .await;
    assert_eq!(st_c, 200);
    assert_eq!(json_c["data"]["series"].as_array().unwrap().len(), 2);

    // 4. Invalid metric / >7 days / >8 series -> 400
    let (st_bad_metric, _) = send_http_get(
        port,
        &format!("/api/v1/monitoring/history?from={from_ms}&to={to_ms}&series=process.cpu"),
        Some(&v_token),
    )
    .await;
    assert_eq!(st_bad_metric, 400);

    let eight_days_ago = to_ms - 8 * 24 * 60 * 60 * 1_000;
    let (st_bad_range, _) = send_http_get(
        port,
        &format!("/api/v1/monitoring/history?from={eight_days_ago}&to={to_ms}&series=cpu.usage"),
        Some(&v_token),
    )
    .await;
    assert_eq!(st_bad_range, 400);

    let (st_bad_series, _) = send_http_get(
        port,
        &format!(
            "/api/v1/monitoring/history?from={from_ms}&to={to_ms}&series=cpu.usage,cpu.usage,cpu.usage,cpu.usage,cpu.usage,cpu.usage,cpu.usage,cpu.usage,cpu.usage"
        ),
        Some(&v_token),
    )
    .await;
    assert_eq!(st_bad_series, 400);

    // 5. Sources discovery -> 200
    let (st_src, json_src) = send_http_get(
        port,
        &format!("/api/v1/monitoring/history/sources?from={from_ms}&to={to_ms}"),
        Some(&v_token),
    )
    .await;
    assert_eq!(st_src, 200);
    let sources = json_src["data"]["sources"].as_array().unwrap();
    assert!(sources
        .iter()
        .any(|s| s["metric_key"] == "cpu.usage" && s["source"] == ""));
    assert!(sources
        .iter()
        .any(|s| s["metric_key"] == "disk.read_speed" && s["source"] == "disk:total"));

    // 6. Static ES5 chart engine route `/dashboard/js/charts.js` -> 200
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect(addr).await.expect("tcp");
    let req = format!(
        "GET /dashboard/js/charts.js HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read");
    let text = String::from_utf8_lossy(&raw);
    assert!(text.starts_with("HTTP/1.1 200 OK"));
    assert!(text.contains("MintDeckCharts"));

    manager.stop().await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn history_end_to_end_collect_flush_query_and_5_concurrent_clients() {
    let dir = unique_temp_dir("e2e-5clients");
    let db_path = dir.join(DATABASE_FILE_NAME);
    let db = Arc::new(Database::initialize_at(db_path.clone()).expect("init db"));
    let pepper = HostPepper::load_or_create_at(&pepper_path_for_db(&db_path)).expect("pepper");
    let pairing = Arc::new(DevicePairingService::new(Arc::clone(&db), pepper).expect("pairing"));
    let monitoring = Arc::new(MonitoringService::new());
    let history_svc = Arc::new(MonitoringHistoryService::new(Arc::clone(&db)));

    // 1. Collect live samples via MonitoringService -> MonitoringHistoryService and flush on shutdown.
    let token = CancellationToken::new();
    assert!(
        history_svc
            .start_if_enabled(true, &monitoring, token.clone())
            .await
    );
    assert!(
        monitoring
            .start_if_enabled(true, Duration::from_millis(60), token.clone())
            .await
    );
    tokio::time::sleep(Duration::from_millis(220)).await;
    token.cancel();
    monitoring.wait_stopped().await;
    history_svc.shutdown_and_wait().await;

    // 2. Seed >7d expired + >24h 10s records and run retention + roll-up relative to now.
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let aligned_now = (now_ms / 60_000) * 60_000;
    let old_8d = aligned_now - 8 * 24 * 60 * 60 * 1_000;
    let old_30h = aligned_now - 30 * 60 * 60 * 1_000;

    db.with_connection(|c| {
        upsert_batch(
            c,
            &[
                HistoryRecordInput {
                    metric_key: "memory.used".to_string(),
                    source: String::new(),
                    avg_value: Some(100.0),
                    min_value: Some(100.0),
                    max_value: Some(100.0),
                    sample_count: 10,
                    error_count: 0,
                    bucket_secs: 10,
                    unit: Some("bytes".to_string()),
                    status: HistoryBucketStatus::Ok,
                    recorded_at: old_8d,
                },
                HistoryRecordInput {
                    metric_key: "memory.used".to_string(),
                    source: String::new(),
                    avg_value: Some(2_000.0),
                    min_value: Some(1_500.0),
                    max_value: Some(2_500.0),
                    sample_count: 10,
                    error_count: 0,
                    bucket_secs: 10,
                    unit: Some("bytes".to_string()),
                    status: HistoryBucketStatus::Ok,
                    recorded_at: old_30h,
                },
            ],
        )
    })
    .unwrap();

    let ret_rep = run_retention_at(&db, now_ms, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(ret_rep.rows_deleted, 1);

    let roll_rep = run_rollup_at(&db, now_ms).await.unwrap();
    assert!(roll_rep.buckets_upserted >= 1);

    // 3. Pair 3 Viewers + 2 Controllers (5 concurrent clients).
    let mut tokens = Vec::with_capacity(5);
    for idx in 0..5 {
        let role = if idx < 3 {
            RemoteRole::Viewer
        } else {
            RemoteRole::Controller
        };
        let role_str = if idx < 3 { "Viewer" } else { "Controller" };
        let dev_id = format!("dev_e2e_{idx}");
        let secret = format!("secret_e2e_client_{idx:02}_012345");
        let req = pairing
            .create_pairing_request(&dev_id, role_str, &secret, "test")
            .unwrap();
        pairing.approve_pairing(&req.request_id, role).unwrap();
        tokens.push(
            pairing
                .claim_pairing(&req.request_id, &secret)
                .unwrap()
                .token,
        );
    }

    let manager = ServerManager::with_all_services(
        0,
        "lo-test".to_string(),
        ServerLimits::default(),
        Some(Arc::clone(&pairing)),
        Some(Arc::clone(&monitoring)),
        Some(Arc::clone(&db)),
    );
    let snap = manager
        .start_on_address(Ipv4Addr::LOCALHOST, 0, "lo-test", "lo-test")
        .await
        .expect("start server");
    let port = snap.configured_port;

    let from_ms = old_30h;
    let to_ms = now_ms + 5_000;
    let hist_path =
        format!("/api/v1/monitoring/history?from={from_ms}&to={to_ms}&series=memory.used");
    let src_path = format!("/api/v1/monitoring/history/sources?from={from_ms}&to={to_ms}");

    let mut handles = Vec::with_capacity(5);
    for tok in tokens {
        let hp = hist_path.clone();
        let sp = src_path.clone();
        handles.push(tokio::spawn(async move {
            let (st_h, j_h) = send_http_get(port, &hp, Some(&tok)).await;
            let (st_s, j_s) = send_http_get(port, &sp, Some(&tok)).await;
            (st_h, j_h, st_s, j_s)
        }));
    }

    let mut expected_point_count = None;
    for h in handles {
        let (st_h, j_h, st_s, j_s) = h.await.expect("client join");
        assert_eq!(st_h, 200);
        assert_eq!(j_h["success"], true);
        let pts = j_h["data"]["series"][0]["points"].as_array().unwrap();
        // Includes at least the >24h 60s roll-up AND the live flushed 10s bucket, never the 8d expired row.
        assert!(
            pts.len() >= 2,
            "expected >=2 split points, got {}",
            pts.len()
        );
        assert_eq!(pts[0]["recorded_at"], old_30h);
        assert_eq!(pts[0]["bucket_secs"], 60);
        assert_eq!(pts.last().unwrap()["bucket_secs"], 10);

        if let Some(prev_len) = expected_point_count {
            assert_eq!(pts.len(), prev_len);
        } else {
            expected_point_count = Some(pts.len());
        }

        assert_eq!(st_s, 200);
        assert_eq!(j_s["success"], true);
        assert!(j_s["data"]["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["metric_key"] == "memory.used"));
    }

    manager.stop().await;
    let _ = fs::remove_dir_all(&dir);
}
