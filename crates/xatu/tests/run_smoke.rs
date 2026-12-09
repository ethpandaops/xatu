#![cfg(feature = "server")]

use std::{
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::json;
use tonic_health::pb::{
    HealthCheckRequest, health_check_response::ServingStatus, health_client::HealthClient,
};
use xatu_proto::xatu::{CreateEventsRequest, DecoratedEvent, event_ingester_client::EventIngesterClient};

struct ProcessGuard(Child);

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn head_event_json(client_name: &str, event_id: &str) -> serde_json::Value {
    json!({
        "event": {
            "name": "BEACON_API_ETH_V1_EVENTS_HEAD_V2",
            "date_time": "2024-01-15T12:00:01.250Z",
            "id": event_id
        },
        "meta": {
            "client": {
                "name": client_name,
                "version": "v1.0.0",
                "id": "run-smoke-id",
                "implementation": "xatu-run-smoke",
                "os": "linux",
                "clock_drift_ms": "-15",
                "ethereum": {
                    "network": { "name": "mainnet", "id": "1" },
                    "consensus": {
                        "implementation": "lighthouse",
                        "version": "Lighthouse/v4.5.6-abc/x86_64-linux"
                    }
                },
                "eth_v1_events_head_v2": {
                    "epoch": { "number": "250003", "start_date_time": "2024-01-15T11:55:12Z" },
                    "slot": { "number": "8000123", "start_date_time": "2024-01-15T12:00:00Z" },
                    "propagation": { "slot_start_diff": "1250" }
                }
            }
        },
        "eth_v1_events_head_v2": {
            "slot": "8000123",
            "block": "0xb10c000000000000000000000000000000000000000000000000000000000001",
            "state": "0x5ae000000000000000000000000000000000000000000000000000000000000c",
            "epoch_transition": true,
            "execution_optimistic": false,
            "previous_duty_dependent_root": "0xd0d000000000000000000000000000000000000000000000000000000000000a",
            "current_duty_dependent_root": "0xd0d000000000000000000000000000000000000000000000000000000000000b"
        }
    })
}

async fn wait_for_serving(child: &mut Child, endpoint: &str, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        let exited = child.try_wait().ok().flatten();
        assert!(
            exited.is_none(),
            "xatu run exited before becoming SERVING: {exited:?}"
        );
        if let Ok(ep) = tonic::transport::Endpoint::from_shared(endpoint.to_string())
            && let Ok(channel) = ep.connect().await
            && let Ok(resp) = HealthClient::new(channel)
                .check(HealthCheckRequest {
                    service: String::new(),
                })
                .await
            && resp.into_inner().status() == ServingStatus::Serving
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "xatu run gRPC health endpoint {endpoint} did not become SERVING within {timeout:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test]
#[ignore = "needs ClickHouse at XATU_CLICKHOUSE_TEST_DSN (default clickhouse://default@127.0.0.1:9000/default)"]
async fn xatu_run_ingests_grpc_and_http_events_to_clickhouse_and_shuts_down_cleanly() {
    let dsn = std::env::var("XATU_CLICKHOUSE_TEST_DSN")
        .unwrap_or_else(|_| "clickhouse://default@127.0.0.1:9000/default".into());
    let [grpc_port, http_port, metrics_port] = xatu_testutil::free_ports().unwrap();

    let run_id = uuid::Uuid::new_v4().simple().to_string();
    let grpc_client_name = format!("xatu-run-grpc-{run_id}");
    let http_client_name = format!("xatu-run-http-{run_id}");

    let config_path = std::env::temp_dir().join(format!("xatu-run-smoke-{run_id}.yaml"));
    let config_yaml = format!(
        r#"logging: info
metricsAddr: "127.0.0.1:{metrics_port}"
clickhouse:
  dsn: "{dsn}"
  migrate: true
  insertSettings:
    insert_quorum: 0
services:
  - name: server
    type: server
    config:
      addr: "127.0.0.1:{grpc_port}"
      httpIngester:
        enabled: true
        addr: "127.0.0.1:{http_port}"
      services:
        eventIngester:
          enabled: true
"#
    );
    std::fs::write(&config_path, config_yaml).unwrap();

    let mut proc = ProcessGuard(
        Command::new(env!("CARGO_BIN_EXE_xatu"))
            .args(["run", "--config"])
            .arg(&config_path)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap(),
    );

    let grpc_endpoint = format!("http://127.0.0.1:{grpc_port}");
    wait_for_serving(&mut proc.0, &grpc_endpoint, Duration::from_secs(30)).await;

    let http = reqwest::Client::new();
    let metrics_resp = http
        .get(format!("http://127.0.0.1:{metrics_port}/metrics"))
        .send()
        .await
        .unwrap();
    assert_eq!(metrics_resp.status(), reqwest::StatusCode::OK);
    let metrics_body = metrics_resp.text().await.unwrap();
    assert!(
        metrics_body.contains("xatu_"),
        "expected xatu Prometheus metrics, got:\n{}",
        &metrics_body[..metrics_body.len().min(500)]
    );

    let grpc_event: DecoratedEvent =
        serde_json::from_value(head_event_json(&grpc_client_name, &format!("grpc-{run_id}"))).unwrap();
    let mut ingester = EventIngesterClient::connect(grpc_endpoint).await.unwrap();
    ingester
        .create_events(CreateEventsRequest {
            events: vec![grpc_event],
        })
        .await
        .unwrap();

    let http_body = json!({
        "events": [head_event_json(&http_client_name, &format!("http-{run_id}"))]
    });
    let http_resp = http
        .post(format!("http://127.0.0.1:{http_port}/v1/events"))
        .json(&http_body)
        .send()
        .await
        .unwrap();
    let http_status = http_resp.status();
    assert_eq!(
        http_status,
        reqwest::StatusCode::ACCEPTED,
        "HTTP ingest failed: {}",
        http_resp.text().await.unwrap_or_default()
    );

    let pid = proc.0.id().to_string();
    let term_status = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
    assert!(term_status.success(), "failed to send SIGTERM to xatu run");

    let exit_deadline = Instant::now() + Duration::from_secs(30);
    let exit_status = loop {
        if let Some(status) = proc.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < exit_deadline,
            "xatu run did not exit within 30s after SIGTERM"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let _ = std::fs::remove_file(&config_path);
    assert!(
        exit_status.success(),
        "xatu run exited non-zero after SIGTERM: {exit_status}"
    );

    let client = xatu_clickhouse::dsn::client(&dsn, &xatu_clickhouse::config::TlsConfig::default()).unwrap();
    for expected_client in [&grpc_client_name, &http_client_name] {
        let query = format!(
            "SELECT toString(count()) FROM beacon_api_eth_v1_events_head WHERE meta_client_name = '{expected_client}'"
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        let count: String = loop {
            let count: String = client.fetch_optional(&query).await.unwrap().unwrap_or_default();
            if count == "1" || Instant::now() >= deadline {
                break count;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        };
        assert_eq!(
            count, "1",
            "expected 1 row in beacon_api_eth_v1_events_head for {expected_client}"
        );
    }
}
