use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use xatu_clickhouse::Writer;
use xatu_clickhouse::config::ClickHouseConfig;
use xatu_clickhouse::route::Route;
use xatu_clickhouse::telemetry::Metrics;
use xatu_proto::xatu::DecoratedEvent;

#[derive(Default)]
struct Seen {
    insert_query_ids: Vec<String>,
    other_bodies: Vec<String>,
}

fn query_param(request_line: &str, name: &str) -> Option<String> {
    let query = request_line.split_whitespace().nth(1)?.split_once('?')?.1;
    query
        .split('&')
        .find_map(|kv| kv.strip_prefix(&format!("{name}=")))
        .map(str::to_string)
}

async fn serve(mut conn: TcpStream, seen: Arc<Mutex<Seen>>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        let Ok(n) = conn.read(&mut chunk).await else {
            return;
        };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let request_line = head.lines().next().unwrap_or_default().to_string();
    if request_line.contains("INSERT") {
        let id = query_param(&request_line, "query_id").unwrap_or_default();
        seen.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert_query_ids
            .push(id);
        while matches!(conn.read(&mut chunk).await, Ok(n) if n > 0) {}
        return;
    }
    let mut body = buf[head_end..].to_vec();
    tokio::time::timeout(Duration::from_millis(300), async {
        while let Ok(n) = conn.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
    })
    .await
    .ok();
    seen.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .other_bodies
        .push(String::from_utf8_lossy(&body).to_string());
    let _ = conn
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await;
}

#[tokio::test]
async fn an_insert_abandoned_on_timeout_is_killed_on_the_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let accept_seen = seen.clone();
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            tokio::spawn(serve(conn, accept_seen.clone()));
        }
    });

    let cfg: ClickHouseConfig = serde_yaml::from_str(&format!(
        "dsn: http://127.0.0.1:{port}/default\nchgo: {{queryTimeout: 300ms, maxRetries: 0, adaptiveLimiter: {{enabled: false}}}}"
    ))
    .unwrap();
    let mut writer = Writer::new(&cfg, Metrics::new("xatu", "abandoned_insert_test")).unwrap();
    let routes: Vec<Arc<dyn Route>> = xatu_clickhouse::route::all().into_iter().map(Arc::from).collect();
    writer.register_routes(&routes);
    let writer = Arc::new(writer);

    let event: DecoratedEvent = serde_json::from_str(
        r#"{"event":{"name":"BEACON_API_ETH_V1_EVENTS_HEAD_V2","date_time":"2026-01-01T00:00:00Z"},"eth_v1_events_head_v2":{"slot":"7","block":"0x01"}}"#,
    )
    .unwrap();
    let result = writer
        .flush_table_events(HashMap::from([(
            "beacon_api_eth_v1_events_head",
            vec![Arc::new(event)],
        )]))
        .await;
    assert!(!result.is_ok(), "the insert must fail with a timeout");

    let mut killed = false;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let seen = seen.lock().unwrap();
        let [id] = seen.insert_query_ids.as_slice() else {
            continue;
        };
        assert!(!id.is_empty(), "the insert carries a query_id");
        killed = seen
            .other_bodies
            .iter()
            .any(|b| b.contains("KILL QUERY") && b.contains(id.as_str()));
        if killed {
            break;
        }
    }
    assert!(killed, "the abandoned insert's query_id is killed");
}
