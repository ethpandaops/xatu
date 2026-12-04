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

struct Script {
    held_inserts: usize,
    kill_answer_delay: Duration,
    inserts: usize,
    log: Vec<String>,
}

type SharedScript = Arc<Mutex<Script>>;

fn scripted_server(listener: TcpListener, held_inserts: usize, kill_answer_delay: Duration) -> SharedScript {
    let script = Arc::new(Mutex::new(Script {
        held_inserts,
        kill_answer_delay,
        inserts: 0,
        log: Vec::new(),
    }));
    let shared = script.clone();
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            tokio::spawn(answer_scripted(conn, shared.clone()));
        }
    });
    script
}

fn record(script: &SharedScript, entry: String) -> Duration {
    let mut s = script.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    s.log.push(entry);
    s.kill_answer_delay
}

async fn read_body(conn: &mut TcpStream, head: &str, mut body: Vec<u8>) -> Option<Vec<u8>> {
    let length = head
        .to_ascii_lowercase()
        .lines()
        .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().to_string()))
        .and_then(|v| v.parse::<usize>().ok());
    let complete = |body: &[u8]| match length {
        Some(length) => body.len() >= length,
        None => body.ends_with(b"0\r\n\r\n"),
    };
    let mut chunk = [0u8; 8192];
    while !complete(&body) {
        match conn.read(&mut chunk).await {
            Ok(n) if n > 0 => body.extend_from_slice(&chunk[..n]),
            _ => return None,
        }
    }
    Some(body)
}

async fn answer_scripted(mut conn: TcpStream, script: SharedScript) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        match conn.read(&mut chunk).await {
            Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
            _ => return,
        }
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let request_line = head.lines().next().unwrap_or_default().to_string();
    let rest = buf[head_end..].to_vec();
    if request_line.contains("INSERT") {
        let id = query_param(&request_line, "query_id").unwrap_or_default();
        let held = {
            let mut s = script.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            s.inserts += 1;
            s.log.push(format!("INSERT {id}"));
            s.inserts <= s.held_inserts
        };
        if held {
            while matches!(conn.read(&mut chunk).await, Ok(n) if n > 0) {}
            return;
        }
        if read_body(&mut conn, &head, rest).await.is_none() {
            return;
        }
    } else {
        let Some(body) = read_body(&mut conn, &head, rest).await else {
            return;
        };
        let body = String::from_utf8_lossy(&body).to_string();
        if body.contains("KILL QUERY") {
            let id = body.split('\'').nth(1).unwrap_or_default().to_string();
            let delay = record(&script, format!("KILL {id}"));
            tokio::time::sleep(delay).await;
            record(&script, format!("KILLED {id}"));
        } else {
            record(&script, body.trim().to_string());
        }
    }
    let _ = conn
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await;
}

fn head_writer(port: u16, writer_config: &str, subsystem: &'static str) -> anyhow::Result<Arc<Writer>> {
    let cfg: ClickHouseConfig = serde_yaml::from_str(&format!(
        "dsn: http://127.0.0.1:{port}/default\nwriter: {{poolMetricsInterval: 0s, adaptiveLimiter: {{enabled: false}}, {writer_config}}}"
    ))?;
    let mut writer = Writer::new(&cfg, Metrics::new("xatu", subsystem))?;
    let routes: Vec<Arc<dyn Route>> = xatu_clickhouse::route::all().into_iter().map(Arc::from).collect();
    writer.register_routes(&routes);
    Ok(Arc::new(writer))
}

fn log_of(script: &SharedScript) -> Vec<String> {
    script
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .log
        .clone()
}

#[tokio::test(start_paused = true)]
async fn a_timed_out_insert_is_retried_only_after_its_kill_was_answered() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let script = scripted_server(listener, 1, Duration::from_secs(2));
    let writer = head_writer(
        port,
        "queryTimeout: 300ms, maxRetries: 1, retryBaseDelay: 100ms, retryMaxDelay: 100ms",
        "retry_after_kill_test",
    )
    .unwrap();

    assert!(flush_head(&writer).await.unwrap(), "the retry is written");
    writer.stop().await;

    let log = log_of(&script);
    let first = log
        .first()
        .and_then(|e| e.strip_prefix("INSERT "))
        .unwrap()
        .to_string();
    let order: Vec<&str> = log
        .iter()
        .filter(|e| e.starts_with("INSERT") || e.starts_with("KILLED"))
        .map(|e| e.split(' ').next().unwrap_or_default())
        .collect();
    assert_eq!(
        order,
        ["INSERT", "KILLED", "INSERT"],
        "the retry is sent only after the first attempt's KILL was answered: {log:?}"
    );
    assert!(
        log.contains(&format!("KILLED {first}")),
        "the KILL targets the first attempt: {log:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn an_insert_abandoned_on_timeout_is_killed_on_the_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let script = scripted_server(listener, 1, Duration::ZERO);
    let writer = head_writer(
        port,
        "queryTimeout: 300ms, maxRetries: 0",
        "abandoned_insert_test",
    )
    .unwrap();

    assert!(
        !flush_head(&writer).await.unwrap(),
        "the insert must fail with a timeout"
    );

    let log = log_of(&script);
    let [insert, kill, killed] = log.as_slice() else {
        panic!("one insert and its KILL reached the server: {log:?}");
    };
    let id = insert.strip_prefix("INSERT ").unwrap();
    assert!(!id.is_empty(), "the insert carries a query_id");
    assert_eq!(
        [kill, killed],
        [&format!("KILL {id}"), &format!("KILLED {id}")],
        "the abandoned insert's query_id is killed before the write fails"
    );
}

#[tokio::test(start_paused = true)]
async fn the_insert_after_an_abandoned_one_waits_for_the_server_to_answer_a_probe() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let script = scripted_server(listener, 1, Duration::ZERO);
    let writer = head_writer(port, "queryTimeout: 300ms, maxRetries: 0", "probe_test").unwrap();

    assert!(!flush_head(&writer).await.unwrap(), "the first insert times out");
    assert!(flush_head(&writer).await.unwrap(), "the second insert is written");
    assert!(flush_head(&writer).await.unwrap(), "the third insert is written");

    let log = log_of(&script);
    let requests: Vec<&str> = log
        .iter()
        .map(|e| e.split(' ').next().unwrap_or_default())
        .collect();
    assert_eq!(
        requests,
        ["INSERT", "KILL", "KILLED", "SELECT", "INSERT", "INSERT"],
        "only the insert after the abandoned one is preceded by SELECT 1: {log:?}"
    );
}

async fn reset_inserts(mut conn: TcpStream, seen: Arc<Mutex<Seen>>) {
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
        return;
    }
    let mut body = buf[head_end..].to_vec();
    while !body.windows(4).any(|w| w == b"SYNC") {
        match conn.read(&mut chunk).await {
            Ok(n) if n > 0 => body.extend_from_slice(&chunk[..n]),
            _ => break,
        }
    }
    seen.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .other_bodies
        .push(String::from_utf8_lossy(&body).to_string());
    let _ = conn
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await;
}

#[tokio::test]
async fn an_insert_whose_connection_resets_is_killed_before_the_write_fails() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let accept_seen = seen.clone();
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            tokio::spawn(reset_inserts(conn, accept_seen.clone()));
        }
    });
    let cfg: ClickHouseConfig = serde_yaml::from_str(&format!(
        "dsn: http://127.0.0.1:{port}/default\nwriter: {{queryTimeout: 30s, maxRetries: 0, adaptiveLimiter: {{enabled: false}}}}"
    ))
    .unwrap();
    let mut writer = Writer::new(&cfg, Metrics::new("xatu", "reset_insert_test")).unwrap();
    let routes: Vec<Arc<dyn Route>> = xatu_clickhouse::route::all().into_iter().map(Arc::from).collect();
    writer.register_routes(&routes);
    let writer = Arc::new(writer);

    assert!(!flush_head(&writer).await.unwrap(), "the reset insert fails");

    let seen = seen.lock().unwrap();
    let [id] = seen.insert_query_ids.as_slice() else {
        panic!("one insert reached the server: {:?}", seen.insert_query_ids);
    };
    assert!(
        seen.other_bodies
            .iter()
            .any(|b| b.contains("KILL QUERY") && b.contains(id.as_str())),
        "the insert whose outcome is unknown is killed before the write reports its failure: {:?}",
        seen.other_bodies
    );
}

fn head_event() -> serde_json::Result<DecoratedEvent> {
    serde_json::from_str(
        r#"{"event":{"name":"BEACON_API_ETH_V1_EVENTS_HEAD_V2","date_time":"2026-01-01T00:00:00Z"},"eth_v1_events_head_v2":{"slot":"7","block":"0x01"}}"#,
    )
}

async fn slow_head_writer(
    admin_dsn: &str,
    admin: &xatu_clickhouse::Client,
    without_kill_grant: bool,
    config: &str,
) -> anyhow::Result<(String, Arc<Writer>)> {
    let database = format!("xatu_abandoned_{}", uuid::Uuid::new_v4().simple());
    admin.execute(&format!("CREATE DATABASE {database}")).await?;
    let route = xatu_clickhouse::route::all()
        .into_iter()
        .find(|r| r.table_name() == "beacon_api_eth_v1_events_head")
        .ok_or_else(|| anyhow::anyhow!("no head route"))?;
    let mut batch = route.new_batch();
    batch.flatten_to(&head_event()?)?;
    let columns: Vec<String> = batch
        .native_input()?
        .columns
        .iter()
        .map(|c| format!("`{}` {}", c.name, c.data_type))
        .collect();
    let table = format!("{database}.beacon_api_eth_v1_events_head");
    for sql in [
        format!("CREATE TABLE {table} ({}) ENGINE = Null", columns.join(", ")),
        format!("CREATE TABLE {database}.stored (slot UInt32) ENGINE = MergeTree ORDER BY tuple()"),
        format!(
            "CREATE MATERIALIZED VIEW {database}.slow TO {database}.stored AS SELECT slot FROM {table} WHERE sleepEachRow(2) = 0"
        ),
    ] {
        admin.execute(&sql).await?;
    }

    let mut base = admin_dsn
        .rsplit_once('/')
        .map_or(admin_dsn, |(b, _)| b)
        .to_string();
    if without_kill_grant {
        let user = format!("{database}_writer");
        admin
            .execute(&format!("CREATE USER {user} IDENTIFIED WITH no_password"))
            .await?;
        admin
            .execute(&format!("GRANT INSERT, SELECT ON {database}.* TO {user}"))
            .await?;
        let (scheme, rest) = base
            .split_once("://")
            .ok_or_else(|| anyhow::anyhow!("DSN without a scheme"))?;
        let host = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
        base = format!("{scheme}://{user}@{host}");
    }
    let cfg: ClickHouseConfig = serde_yaml::from_str(&format!("dsn: {base}/{database}\n{config}"))?;
    let mut writer = Writer::new(&cfg, Metrics::new("xatu", "abandoned_insert_server_test"))?;
    writer.register_routes(&[Arc::from(route)]);
    Ok((database, Arc::new(writer)))
}

async fn flush_head(writer: &Arc<Writer>) -> anyhow::Result<bool> {
    let result = writer
        .flush_table_events(HashMap::from([(
            "beacon_api_eth_v1_events_head",
            vec![Arc::new(head_event()?)],
        )]))
        .await;
    Ok(result.is_ok())
}

async fn abandoned_insert_on_server(admin_dsn: &str) -> anyhow::Result<Vec<(String, String)>> {
    let admin = xatu_clickhouse::dsn::client(admin_dsn, &xatu_clickhouse::config::TlsConfig::default())?;
    let (database, writer) = slow_head_writer(
        admin_dsn,
        &admin,
        true,
        "writer: {queryTimeout: 500ms, maxRetries: 0, adaptiveLimiter: {enabled: false}}",
    )
    .await?;
    if flush_head(&writer).await? {
        anyhow::bail!("the insert must fail with a timeout");
    }
    writer.stop().await;
    tokio::time::sleep(Duration::from_secs(3)).await;

    admin.execute("SYSTEM FLUSH LOGS").await?;
    let mut rows: Vec<(String, String)> = admin
        .fetch_all(&format!(
            "SELECT 'rows', toString(count()) FROM {database}.stored \
             UNION ALL SELECT 'insert', toString(exception_code) FROM system.query_log \
             WHERE has(databases, '{database}') AND query_kind = 'Insert' AND type != 'QueryStart' \
             UNION ALL SELECT 'ended before it could commit', toString(query_duration_ms < 2000) FROM system.query_log \
             WHERE has(databases, '{database}') AND query_kind = 'Insert' AND type != 'QueryStart'"
        ))
        .await?;
    admin.execute(&format!("DROP DATABASE {database} SYNC")).await?;
    admin
        .execute(&format!("DROP USER IF EXISTS {database}_writer"))
        .await?;
    rows.sort();
    Ok(rows)
}

fn ended_by_the_server_before_commit() -> Vec<(String, String)> {
    [
        ("ended before it could commit", "1"),
        ("insert", "159"),
        ("rows", "0"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .to_vec()
}

fn test_dsn(var: &str, default: &str) -> String {
    std::env::var(var).unwrap_or_else(|_| default.into())
}

#[tokio::test]
#[ignore = "needs ClickHouse with its native port at XATU_CLICKHOUSE_TEST_DSN (default clickhouse://default@127.0.0.1:9000/default)"]
async fn a_timed_out_insert_ends_on_the_server_without_kill_over_the_native_protocol() {
    let dsn = test_dsn(
        "XATU_CLICKHOUSE_TEST_DSN",
        "clickhouse://default@127.0.0.1:9000/default",
    );
    assert_eq!(
        abandoned_insert_on_server(&dsn).await.unwrap(),
        ended_by_the_server_before_commit(),
        "a writer without the KILL grant has its timed-out insert ended by the server (TIMEOUT_EXCEEDED) before it committed any row"
    );
}

#[tokio::test]
#[ignore = "needs ClickHouse with its HTTP port at XATU_CLICKHOUSE_TEST_HTTP_DSN (default http://default@127.0.0.1:8123/default)"]
async fn a_timed_out_insert_ends_on_the_server_without_kill_over_http() {
    let dsn = test_dsn(
        "XATU_CLICKHOUSE_TEST_HTTP_DSN",
        "http://default@127.0.0.1:8123/default",
    );
    assert_eq!(
        abandoned_insert_on_server(&dsn).await.unwrap(),
        ended_by_the_server_before_commit(),
        "a writer without the KILL grant has its timed-out insert ended by the server (TIMEOUT_EXCEEDED) before it committed any row"
    );
}

#[tokio::test]
#[ignore = "needs ClickHouse with its native port at XATU_CLICKHOUSE_TEST_DSN (default clickhouse://default@127.0.0.1:9000/default)"]
async fn a_connection_abandoned_mid_insert_is_not_reused_over_the_native_protocol() {
    let dsn = test_dsn(
        "XATU_CLICKHOUSE_TEST_DSN",
        "clickhouse://default@127.0.0.1:9000/default",
    );
    let admin = xatu_clickhouse::dsn::client(&dsn, &xatu_clickhouse::config::TlsConfig::default()).unwrap();
    let (database, writer) =
        slow_head_writer(
            &dsn,
            &admin,
            false,
            "writer: {queryTimeout: 500ms, maxRetries: 0, maxConns: 1}\ndefaults: {insertSettings: {max_execution_time: 0}}",
        )
            .await
            .unwrap();
    assert!(!flush_head(&writer).await.unwrap(), "the first insert times out");
    assert!(
        !flush_head(&writer).await.unwrap(),
        "the second insert probes the server, then times out"
    );
    tokio::time::sleep(Duration::from_secs(3)).await;
    admin
        .execute(&format!("DROP VIEW {database}.slow"))
        .await
        .unwrap();
    let third = flush_head(&writer).await.unwrap();
    writer.stop().await;
    admin
        .execute(&format!("DROP DATABASE {database} SYNC"))
        .await
        .unwrap();
    assert!(
        third,
        "the next insert gets a connection without the abandoned insert's answer"
    );
}

fn from_hex(hex: &str) -> Result<Vec<u8>, std::num::ParseIntError> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect()
}

const SERVER_HELLO: &str = "000a436c69636b486f7573651908cfa903035554430466616b652100b2f5ea9976177c1204";
const SELECT_ONE_ANSWER: &str = concat!(
    "0100010002ffffffff00010001310555496e743800",
    "0100010002ffffffff00010101310555496e74380001",
    "05",
);

async fn answer_insert_with(mut conn: TcpStream, hello: Vec<u8>, answer: Vec<u8>) {
    let mut chunk = [0u8; 8192];
    if !matches!(conn.read(&mut chunk).await, Ok(n) if n > 0) {
        return;
    }
    let _ = conn.write_all(&hello).await;
    let mut received = Vec::new();
    while let Ok(n) = conn.read(&mut chunk).await {
        if n == 0 {
            return;
        }
        received.extend_from_slice(&chunk[..n]);
        if received.windows(6).any(|w| w == b"INSERT") || received.windows(4).any(|w| w == b"KILL") {
            break;
        }
    }
    let _ = conn.write_all(&answer).await;
    while matches!(conn.read(&mut chunk).await, Ok(n) if n > 0) {}
}

#[tokio::test]
async fn an_insert_answered_with_another_querys_result_fails_over_the_native_protocol() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hello = from_hex(SERVER_HELLO).unwrap();
    let answer = from_hex(SELECT_ONE_ANSWER).unwrap();
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            tokio::spawn(answer_insert_with(conn, hello.clone(), answer.clone()));
        }
    });
    let cfg: ClickHouseConfig = serde_yaml::from_str(&format!(
        "dsn: clickhouse://default@127.0.0.1:{port}/default\nwriter: {{queryTimeout: 5s, maxRetries: 0, adaptiveLimiter: {{enabled: false}}}}"
    ))
    .unwrap();
    let mut writer = Writer::new(&cfg, Metrics::new("xatu", "out_of_sync_insert_test")).unwrap();
    let routes: Vec<Arc<dyn Route>> = xatu_clickhouse::route::all().into_iter().map(Arc::from).collect();
    writer.register_routes(&routes);
    let writer = Arc::new(writer);
    assert!(
        !flush_head(&writer).await.unwrap(),
        "an insert whose answer is a SELECT 1 result followed by the end of the query must not count as written"
    );
}

const UNKNOWN_TABLE_EXCEPTION: &str = concat!(
    "02",
    "3c000000",
    "0d44423a3a457863657074696f6e",
    "0d556e6b6e6f776e207461626c65",
    "00",
    "00",
);

#[derive(Default)]
struct NativeSeen {
    connections: usize,
    inserts: usize,
    kills: usize,
}

async fn refuse_native_inserts(
    mut conn: TcpStream,
    hello: Vec<u8>,
    refusal: Vec<u8>,
    seen: Arc<Mutex<NativeSeen>>,
) {
    let count = |received: &[u8], what: &[u8]| received.windows(what.len()).filter(|w| *w == what).count();
    let answer = from_hex(SELECT_ONE_ANSWER).unwrap_or_default();
    seen.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .connections += 1;
    let mut chunk = [0u8; 8192];
    if !matches!(conn.read(&mut chunk).await, Ok(n) if n > 0) {
        return;
    }
    let _ = conn.write_all(&hello).await;
    let mut received = Vec::new();
    let (mut inserts, mut kills, mut selects) = (0, 0, 0);
    while let Ok(n) = conn.read(&mut chunk).await {
        if n == 0 {
            return;
        }
        received.extend_from_slice(&chunk[..n]);
        let (new_inserts, new_kills, new_selects) = (
            count(&received, b"INSERT"),
            count(&received, b"KILL"),
            count(&received, b"SELECT"),
        );
        {
            let mut seen = seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            seen.inserts += new_inserts - inserts;
            seen.kills += new_kills - kills;
        }
        for _ in inserts..new_inserts {
            let _ = conn.write_all(&refusal).await;
        }
        for _ in (kills + selects)..(new_kills + new_selects) {
            let _ = conn.write_all(&answer).await;
        }
        (inserts, kills, selects) = (new_inserts, new_kills, new_selects);
    }
}

#[tokio::test]
async fn an_insert_the_server_refuses_is_not_killed_and_keeps_its_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hello = from_hex(SERVER_HELLO).unwrap();
    let refusal = from_hex(UNKNOWN_TABLE_EXCEPTION).unwrap();
    let seen = Arc::new(Mutex::new(NativeSeen::default()));
    let accept_seen = seen.clone();
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            tokio::spawn(refuse_native_inserts(
                conn,
                hello.clone(),
                refusal.clone(),
                accept_seen.clone(),
            ));
        }
    });
    let cfg: ClickHouseConfig = serde_yaml::from_str(&format!(
        "dsn: clickhouse://default@127.0.0.1:{port}/default\nwriter: {{queryTimeout: 5s, maxRetries: 0, adaptiveLimiter: {{enabled: false}}}}"
    ))
    .unwrap();
    let mut writer = Writer::new(&cfg, Metrics::new("xatu", "refused_insert_test")).unwrap();
    let routes: Vec<Arc<dyn Route>> = xatu_clickhouse::route::all().into_iter().map(Arc::from).collect();
    writer.register_routes(&routes);
    let writer = Arc::new(writer);

    for attempt in ["first", "second"] {
        let result = writer
            .flush_table_events(HashMap::from([(
                "beacon_api_eth_v1_events_head",
                vec![Arc::new(head_event().unwrap())],
            )]))
            .await;
        assert_eq!(
            result.error_message().unwrap_or_default(),
            "table beacon_api_eth_v1_events_head write failed: sending batch for beacon_api_eth_v1_events_head: Code: 60. Unknown table",
            "the {attempt} insert fails with the server's exception"
        );
    }
    writer.stop().await;

    let seen = seen.lock().unwrap();
    assert_eq!(
        (seen.connections, seen.inserts, seen.kills),
        (1, 2, 0),
        "both refused inserts ran on one connection and neither was killed"
    );
}
