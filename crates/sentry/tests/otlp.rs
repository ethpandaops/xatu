#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use std::{
    io::Write,
    net::SocketAddr,
    path::Path,
    sync::{Arc, Mutex},
};

use opentelemetry_proto::tonic::{
    collector::{
        logs::v1::{ExportLogsServiceRequest, logs_service_client::LogsServiceClient},
        metrics::v1::{
            ExportMetricsServiceRequest, ExportMetricsServiceResponse,
            metrics_service_client::MetricsServiceClient,
        },
    },
    common::v1::{AnyValue, InstrumentationScope, KeyValue, any_value::Value},
    logs::v1::{LogRecord, ResourceLogs, ScopeLogs},
    metrics::v1::{
        AggregationTemporality, DataPointFlags, Metric, NumberDataPoint, ResourceMetrics, ScopeMetrics, Sum,
        metric::Data, number_data_point,
    },
    resource::v1::Resource,
};
use prost::Message;
use serde_json::{Value as Json, json};
use xatu_proto::xatu::{
    ClientMeta, DecoratedEvent, Meta, decorated_event::Data as EventData, event::Name,
    telemetry::metrics::sum,
};
use xatu_sentry::otlp::{Admission, Config, Receiver};

#[path = "otlp/orbit.rs"]
mod orbit;

#[path = "otlp/pq_wap.rs"]
mod pq_wap;

const PROCESS_ID: &str = "6f1c1f4e-3a4b-4c55-8d2e-7b9a0c1d2e3f";

#[derive(Default)]
struct Outputs {
    meta_error: Option<String>,
    admissions: Vec<Admission>,
    events: Vec<DecoratedEvent>,
}

struct Harness {
    outputs: Arc<Mutex<Outputs>>,
    grpc: SocketAddr,
    http: SocketAddr,
    _receiver: Receiver,
}

impl Harness {
    async fn start() -> Self {
        Self::with_metric_prefixes(&["eth.cl.gossip."]).await
    }

    async fn with_metric_prefixes(prefixes: &[&str]) -> Self {
        Self::with_config(Config {
            enabled: true,
            grpc_addr: "127.0.0.1:0".into(),
            http_addr: "127.0.0.1:0".into(),
            metric_name_prefixes: prefixes.iter().map(|prefix| (*prefix).into()).collect(),
            omit_event_ids: false,
        })
        .await
    }

    async fn with_config(config: Config) -> Self {
        let outputs = Arc::new(Mutex::new(Outputs::default()));
        let (meta, emit) = (outputs.clone(), outputs.clone());
        let receiver = Receiver::new(
            config,
            Arc::new(move || match &meta.lock().unwrap().meta_error {
                Some(e) => Err(anyhow::anyhow!("{e}")),
                None => Ok(ClientMeta {
                    name: "test-sentry".into(),
                    ..Default::default()
                }),
            }),
            Arc::new(move |mut event: DecoratedEvent, client: Arc<ClientMeta>, _| {
                event.meta = Some(Meta {
                    client: Some((*client).clone()),
                    server: None,
                });
                let mut o = emit.lock().unwrap();
                let admission = o
                    .admissions
                    .get(o.events.len())
                    .copied()
                    .unwrap_or(Admission::Admitted);
                o.events.push(event);
                Box::pin(async move { admission })
            }),
        )
        .unwrap();
        let (grpc, http) = receiver.start().await.unwrap();
        Self {
            outputs,
            grpc: grpc.unwrap(),
            http: http.unwrap(),
            _receiver: receiver,
        }
    }

    fn take_events(&self) -> Vec<DecoratedEvent> {
        std::mem::take(&mut self.outputs.lock().unwrap().events)
    }

    async fn logs(&self) -> LogsServiceClient<tonic::transport::Channel> {
        LogsServiceClient::connect(format!("http://{}", self.grpc))
            .await
            .unwrap()
    }

    async fn post(
        &self,
        path: &str,
        content_type: &str,
        encoding: Option<&str>,
        body: Vec<u8>,
    ) -> (u16, Vec<u8>) {
        let mut req = reqwest::Client::new()
            .post(format!("http://{}{path}", self.http))
            .header("content-type", content_type)
            .body(body);
        if let Some(encoding) = encoding {
            req = req.header("content-encoding", encoding);
        }
        let rsp = req.send().await.unwrap();
        (rsp.status().as_u16(), rsp.bytes().await.unwrap().to_vec())
    }
}

/// `google.rpc.Status`, the OTLP/HTTP error body.
#[derive(Clone, PartialEq, prost::Message)]
struct RpcStatus {
    #[prost(int32, tag = "1")]
    code: i32,
    #[prost(string, tag = "2")]
    message: String,
}

fn string(key: &str, value: &str) -> KeyValue {
    KeyValue {
        key: key.into(),
        value: Some(AnyValue {
            value: Some(Value::StringValue(value.into())),
        }),
        ..Default::default()
    }
}

fn any_value(v: &Json) -> AnyValue {
    let value = match v {
        Json::String(s) => Value::StringValue(s.clone()),
        Json::Bool(b) => Value::BoolValue(*b),
        Json::Number(n) if n.is_f64() => Value::DoubleValue(n.as_f64().unwrap()),
        Json::Number(n) => Value::IntValue(n.as_i64().unwrap()),
        Json::Array(a) => Value::ArrayValue(opentelemetry_proto::tonic::common::v1::ArrayValue {
            values: a.iter().map(any_value).collect(),
        }),
        Json::Object(m) => Value::KvlistValue(opentelemetry_proto::tonic::common::v1::KeyValueList {
            values: m
                .iter()
                .map(|(k, v)| KeyValue {
                    key: k.clone(),
                    value: Some(any_value(v)),
                    ..Default::default()
                })
                .collect(),
        }),
        Json::Null => return AnyValue::default(),
    };
    AnyValue { value: Some(value) }
}

/// The `error.type` a record's outcome requires, as the spec fixtures expect.
fn error_type(record: &Json) -> Option<String> {
    let name = record["event_name"].as_str().unwrap();
    let modern = matches!(
        record["schema_version"].as_str(),
        Some("eth.telemetry/0.5" | "eth.telemetry/0.6")
    );
    let v06 = record["schema_version"] == "eth.telemetry/0.6";
    let data = &record["data"];
    let of = |d: &Json, failures: &[&str]| -> Option<String> {
        let outcome = d["outcome"].as_str().unwrap_or_default();
        if !failures.contains(&outcome) {
            return None;
        }
        match d["reason"].as_str() {
            Some(r) if !r.is_empty() && r != "none" => Some(r.into()),
            _ => Some(outcome.into()),
        }
    };
    match (name, modern) {
        ("eth.cl.object_publication", _) => of(&data["result"], &["failed"]),
        ("eth.cl.object_processed", true) => of(data, &["rejected", "error", "dropped", "decode_error"])
            .or_else(|| of(&data["admission"], &["rejected"])),
        ("eth.cl.object_stage", true) => of(data, &["invalid", "error"]),
        ("eth.cl.object_published", false) => of(data, &["failed", "not_observed"]),
        ("eth.cl.object_processed", false) => of(
            data,
            &[
                "rejected",
                "decode_error",
                "error",
                "dropped",
                "expired",
                "cancelled",
            ],
        ),
        ("eth.cl.object_stage", false) => of(data, &["invalid", "error", "cancelled"]),
        ("pq.aggregate_receive_incomplete" | "pq.operation_completed", _) if v06 => {
            of(data, &["failed", "expired"])
        }
        ("pq.aggregate_publication", _) if v06 => of(&data["result"], &["failed"]),
        ("pq.aggregate_processed", _) if v06 => {
            if data["pool_outcome"] == "error" {
                return Some(
                    data["pool_reason"]
                        .as_str()
                        .filter(|r| *r != "none")
                        .unwrap_or("error")
                        .into(),
                );
            }
            of(data, &["rejected", "error", "dropped", "decode_error"])
                .or_else(|| of(&data["admission"], &["rejected"]))
        }
        ("pq.validation_batch", _) if v06 => of(data, &["failed"]),
        ("pq.duty_completed", _) if v06 => of(data, &["failed", "unavailable", "missed_deadline"]),
        ("eth.orbit.duty_completed", _) => of(data, &["failed", "missed_deadline"]),
        ("eth.orbit.proposal_attempt", _) => of(data, &["failed"]),
        ("eth.orbit.block_verification", _) => of(data, &["invalid", "failed"]),
        _ => None,
    }
}

fn log_record(record: &Json) -> LogRecord {
    let name = record["event_name"].as_str().unwrap();
    let prefix = match name {
        "eth.cl.traffic_context" | "eth.cl.traffic_object_bytes" => "eth.cl.traffic.",
        n if n.starts_with("eth.cl.") => "eth.cl.",
        n if n.starts_with("eth.orbit.") => "eth.orbit.",
        _ => "pq.",
    };
    let mut attributes = vec![
        string(
            "eth.telemetry.schema_version",
            record["schema_version"].as_str().unwrap(),
        ),
        string("eth.telemetry.context_id", record["context_id"].as_str().unwrap()),
        string("eth.telemetry.mode", record["mode"].as_str().unwrap()),
        KeyValue {
            key: "eth.telemetry.event_seq".into(),
            value: Some(any_value(&record["event_seq"])),
            ..Default::default()
        },
    ];
    for (k, v) in record["data"].as_object().unwrap() {
        attributes.push(KeyValue {
            key: format!("{prefix}{k}"),
            value: Some(any_value(v)),
            ..Default::default()
        });
    }
    if let Some(t) = error_type(record) {
        attributes.push(string("error.type", &t));
    }
    LogRecord {
        event_name: name.into(),
        time_unix_nano: record["timestamp_unix_ns"].as_str().unwrap().parse().unwrap(),
        attributes,
        ..Default::default()
    }
}

fn logs_request(record: &Json) -> ExportLogsServiceRequest {
    let resource = Resource {
        attributes: vec![
            string("eth.node.id", record["node_id"].as_str().unwrap()),
            string(
                "service.name",
                record["service_name"].as_str().unwrap_or("example-bn"),
            ),
            string("service.instance.id", record["process_id"].as_str().unwrap()),
        ],
        ..Default::default()
    };
    ExportLogsServiceRequest {
        resource_logs: vec![ResourceLogs {
            resource: Some(resource),
            scope_logs: vec![ScopeLogs {
                log_records: vec![log_record(record)],
                ..Default::default()
            }],
            ..Default::default()
        }],
    }
}

/// Every record of the spec fixtures, and whether it sits in an `invalid` list.
fn fixtures() -> Vec<(String, Json, bool)> {
    fn walk(v: &Json, invalid: bool, out: &mut Vec<(Json, bool)>) {
        match v {
            Json::Object(m) if m.contains_key("event_name") && m.contains_key("data") => {
                out.push((v.clone(), invalid));
            }
            Json::Object(m) => {
                for (k, v) in m {
                    walk(v, invalid || k == "invalid", out);
                }
            }
            Json::Array(a) => a.iter().for_each(|v| walk(v, invalid, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for family in ["pq", "cl"] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/otlp")
            .join(family);
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        for file in files
            .iter()
            .filter(|f| f.extension().is_some_and(|e| e == "json"))
        {
            let json: Json = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
            let mut records = Vec::new();
            walk(&json, false, &mut records);
            let name = file.file_name().unwrap().to_string_lossy().to_string();
            out.extend(records.into_iter().map(|(r, i)| (name.clone(), r, i)));
        }
    }
    out
}

fn converted(name: &str, version: &str) -> bool {
    let versions: &[&str] = match name {
        "pq.aggregate_published" | "eth.cl.object_published" => &["eth.telemetry/0.4"],
        "pq.aggregate_publication" | "eth.cl.object_publication" => {
            &["eth.telemetry/0.5", "eth.telemetry/0.6"]
        }
        "pq.aggregate_receive_incomplete"
        | "eth.cl.traffic_object_bytes"
        | "eth.cl.attestation_subscription" => &["eth.telemetry/0.6"],
        n if n.starts_with("pq.") || n.starts_with("eth.cl.") && n != "eth.cl.packet_sent" => {
            &["eth.telemetry/0.4", "eth.telemetry/0.5", "eth.telemetry/0.6"]
        }
        _ => &[],
    };
    versions.contains(&version)
}

#[tokio::test]
async fn spec_fixtures_are_accepted_or_rejected_as_the_spec_says() {
    let h = Harness::start().await;
    let mut client = h.logs().await;
    let (mut accepted, mut rejected) = (0, 0);
    for (file, record, invalid) in fixtures() {
        let name = record["event_name"].as_str().unwrap().to_string();
        let version = record["schema_version"].as_str().unwrap().to_string();
        let rsp = client.export(logs_request(&record)).await.unwrap().into_inner();
        let events = h.take_events();
        let what = format!("{file}: {name} {version} seq {}", record["event_seq"]);
        if !converted(&name, &version) {
            assert!(
                rsp.partial_success.is_none(),
                "{what}: unsupported records are accepted"
            );
            assert_eq!(events, [], "{what}");
        } else if invalid {
            let p = rsp.partial_success.unwrap_or_default();
            assert_eq!(p.rejected_log_records, 1, "{what}: accepted an invalid record");
            assert!(
                p.error_message.starts_with(&format!("{name}: ")),
                "{what}: {}",
                p.error_message
            );
            assert_eq!(events, [], "{what}");
            rejected += 1;
        } else {
            assert!(rsp.partial_success.is_none(), "{what}: {:?}", rsp.partial_success);
            let [event] = events.as_slice() else {
                panic!("{what}: {} events", events.len());
            };
            let e = event.event.as_ref().unwrap();
            let want = format!(
                "OTEL_{}",
                name.trim_start_matches("eth.").replace('.', "_").to_uppercase()
            );
            assert_eq!(Name::try_from(e.name).unwrap().as_str_name(), want, "{what}");
            let ns: i64 = record["timestamp_unix_ns"].as_str().unwrap().parse().unwrap();
            let at = e.date_time.unwrap();
            assert_eq!(
                (at.seconds, at.nanos),
                (ns / 1_000_000_000, (ns % 1_000_000_000) as i32),
                "{what}"
            );
            assert_eq!(
                event.meta.as_ref().unwrap().client.as_ref().unwrap().name,
                "test-sentry"
            );
            accepted += 1;
        }
    }
    assert_eq!((accepted, rejected), (896, 243));
}

#[tokio::test]
async fn rejections_report_the_first_error_and_count_every_record() {
    let h = Harness::start().await;
    let fixtures = fixtures();
    let valid = &fixtures
        .iter()
        .find(|(f, r, invalid)| f == "examples-05.json" && !invalid && r["event_name"] == "pq.context")
        .unwrap()
        .1;
    let mut req = logs_request(valid);
    let records = &mut req.resource_logs[0].scope_logs[0].log_records;
    let mut missing_mode = records[0].clone();
    missing_mode
        .attributes
        .retain(|kv| kv.key != "eth.telemetry.mode");
    let mut bad_mode = records[0].clone();
    for kv in &mut bad_mode.attributes {
        if kv.key == "eth.telemetry.mode" {
            kv.value = Some(AnyValue {
                value: Some(Value::StringValue("tab\there".into())),
            });
        }
    }
    let mut unsupported = records[0].clone();
    unsupported.event_name = "pq.unknown".into();
    records.extend([missing_mode, bad_mode, unsupported]);

    let rsp = h.logs().await.export(req).await.unwrap().into_inner();
    let p = rsp.partial_success.unwrap();
    assert_eq!(p.rejected_log_records, 2);
    assert_eq!(
        p.error_message,
        "pq.context: attributes.eth.telemetry.mode: required field is missing"
    );
    assert_eq!(h.take_events().len(), 1);

    let mut req = logs_request(valid);
    let record = &mut req.resource_logs[0].scope_logs[0].log_records[0];
    for kv in &mut record.attributes {
        if kv.key == "eth.telemetry.mode" {
            kv.value = Some(AnyValue {
                value: Some(Value::StringValue("tab\there".into())),
            });
        }
    }
    let p = h
        .logs()
        .await
        .export(req)
        .await
        .unwrap()
        .into_inner()
        .partial_success
        .unwrap();
    assert_eq!(
        p.error_message,
        r#"pq.context: attributes.eth.telemetry.mode: "tab\there" is not one of [production experiment replay]"#
    );
}

type Case<'a> = (&'a [Admission], Result<(i64, &'a str), &'a str>);

#[tokio::test]
async fn output_admission_maps_to_partial_success_or_unavailable() {
    let h = Harness::start().await;
    let fixtures = fixtures();
    let valid = &fixtures
        .iter()
        .find(|(f, r, invalid)| f == "examples-05.json" && !invalid && r["event_name"] == "pq.context")
        .unwrap()
        .1;
    let two = {
        let mut req = logs_request(valid);
        let records = &mut req.resource_logs[0].scope_logs[0].log_records;
        records.push(records[0].clone());
        req
    };
    let cases: &[Case<'_>] = &[
        (&[Admission::Admitted, Admission::Admitted], Ok((0, ""))),
        (&[Admission::Filtered, Admission::Unknown], Ok((0, ""))),
        (
            &[Admission::Rejected, Admission::Admitted],
            Ok((1, "Sentry output admission failed")),
        ),
        (
            &[Admission::Incomplete, Admission::Filtered],
            Ok((1, "Sentry output admission failed")),
        ),
        (
            &[Admission::Unavailable, Admission::Admitted],
            Ok((1, "Sentry output admission failed")),
        ),
        (
            &[Admission::Unavailable, Admission::Rejected],
            Err("output admission is temporarily unavailable"),
        ),
        (
            &[Admission::Unavailable, Admission::Filtered],
            Err("output admission is temporarily unavailable"),
        ),
    ];
    for (admissions, want) in cases {
        h.outputs.lock().unwrap().admissions = admissions.to_vec();
        let got = h.logs().await.export(two.clone()).await;
        h.take_events();
        match (got, want) {
            (Ok(rsp), Ok((rejected, message))) => {
                let p = rsp.into_inner().partial_success.unwrap_or_default();
                assert_eq!(
                    (p.rejected_log_records, p.error_message.as_str()),
                    (*rejected, *message),
                    "{admissions:?}"
                );
            }
            (Err(status), Err(message)) => {
                assert_eq!(status.code(), tonic::Code::Unavailable, "{admissions:?}");
                assert_eq!(status.message(), *message, "{admissions:?}");
            }
            (got, _) => panic!("{admissions:?}: {got:?}"),
        }
    }
}

#[tokio::test]
async fn telemetry_received_before_the_metadata_is_exported_once_it_is_available() {
    let h = Harness::start().await;
    let fixtures = fixtures();
    let context = &fixtures
        .iter()
        .find(|(f, r, invalid)| f == "examples-05.json" && !invalid && r["event_name"] == "pq.context")
        .unwrap()
        .1;
    let req = logs_request(context);
    h.outputs.lock().unwrap().meta_error = Some("genesis is not available".into());

    let rsp = h.logs().await.export(req.clone()).await.unwrap().into_inner();
    assert_eq!(rsp.partial_success, None);
    let (code, _) = h
        .post("/v1/logs", "application/x-protobuf", None, req.encode_to_vec())
        .await;
    assert_eq!(code, 200);
    assert_eq!(h.take_events(), []);

    h.outputs.lock().unwrap().meta_error = None;
    let mut events = Vec::new();
    for _ in 0..100 {
        events.extend(h.take_events());
        if events.len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(events.len(), 2);
    assert!(
        events
            .iter()
            .all(|e| e.meta.as_ref().unwrap().client.as_ref().unwrap().name == "test-sentry")
    );
}

#[tokio::test]
async fn telemetry_that_would_wait_beyond_the_limit_is_refused_as_unavailable() {
    let h = Harness::start().await;
    let fixtures = fixtures();
    let context = &fixtures
        .iter()
        .find(|(f, r, invalid)| f == "examples-05.json" && !invalid && r["event_name"] == "pq.context")
        .unwrap()
        .1;
    let mut large = logs_request(context);
    large.resource_logs[0].schema_url = "x".repeat(15 << 20);
    h.outputs.lock().unwrap().meta_error = Some("genesis is not available".into());

    for _ in 0..2 {
        h.logs().await.export(large.clone()).await.unwrap();
    }
    let message = "client metadata is not available yet: genesis is not available";
    let status = h.logs().await.export(large.clone()).await.unwrap_err();
    assert_eq!(status.code(), tonic::Code::Unavailable);
    assert_eq!(status.message(), message);
    let (code, body) = h
        .post("/v1/logs", "application/x-protobuf", None, large.encode_to_vec())
        .await;
    assert_eq!(code, 503);
    let status = RpcStatus::decode(body.as_slice()).unwrap();
    assert_eq!(status.code, tonic::Code::Unavailable as i32);
    assert_eq!(status.message, message);
    assert_eq!(h.take_events(), []);
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(data).unwrap();
    gz.finish().unwrap()
}

#[tokio::test]
async fn otlp_http_maps_failures_to_status_codes() {
    let h = Harness::start().await;
    let fixtures = fixtures();
    let valid = &fixtures
        .iter()
        .find(|(f, r, invalid)| f == "examples-05.json" && !invalid && r["event_name"] == "pq.context")
        .unwrap()
        .1;
    let body = logs_request(valid).encode_to_vec();
    let pb = "application/x-protobuf";

    let status = |code: u16, rsp: (u16, Vec<u8>)| -> (i32, String) {
        assert_eq!(rsp.0, code);
        let s = RpcStatus::decode(rsp.1.as_slice()).unwrap();
        (s.code, s.message)
    };

    assert_eq!(
        h.post("/v1/logs", pb, None, body.clone()).await,
        (200, Vec::new())
    );
    assert_eq!(
        h.post(
            "/v1/logs",
            "Application/X-Protobuf; charset=utf-8",
            Some("gzip"),
            gzip(&body)
        )
        .await,
        (200, Vec::new())
    );
    assert_eq!(h.take_events().len(), 2);

    let rsp = reqwest::get(format!("http://{}/v1/logs", h.http)).await.unwrap();
    assert_eq!(rsp.status().as_u16(), 405);
    let s = RpcStatus::decode(rsp.bytes().await.unwrap().as_ref()).unwrap();
    assert_eq!((s.code, s.message.as_str()), (12, "only POST is supported"));

    for content_type in [
        "application/json",
        "",
        "application/x-protobuf; charset",
        "application/x-protobuf/extra",
    ] {
        assert_eq!(
            status(415, h.post("/v1/logs", content_type, None, body.clone()).await),
            (3, "only application/x-protobuf is supported".into()),
            "{content_type}"
        );
    }
    assert_eq!(
        status(400, h.post("/v1/logs", pb, None, vec![0xff, 0xff]).await),
        (3, "invalid ExportLogsServiceRequest".into())
    );
    assert_eq!(
        status(400, h.post("/v1/metrics", pb, None, vec![0xff, 0xff]).await),
        (3, "invalid ExportMetricsServiceRequest".into())
    );
    assert_eq!(
        status(400, h.post("/v1/logs", pb, Some("br"), body.clone()).await),
        (3, r#"unsupported content encoding "br""#.into())
    );
    assert_eq!(
        status(400, h.post("/v1/logs", pb, Some("gzip"), body.clone()).await),
        (3, "invalid gzip body: gzip: invalid header".into())
    );
    assert_eq!(
        status(400, h.post("/v1/logs", pb, Some("gzip"), Vec::new()).await),
        (3, "invalid gzip body: EOF".into())
    );
    let zipped = gzip(&body);
    assert_eq!(
        status(
            400,
            h.post("/v1/logs", pb, Some("gzip"), zipped[..zipped.len() - 4].to_vec())
                .await
        ),
        (3, "failed to read body: unexpected EOF".into())
    );
    assert_eq!(
        status(400, h.post("/v1/logs", pb, None, vec![0; (16 << 20) + 1]).await),
        (3, "failed to read body: http: request body too large".into())
    );
    assert_eq!(
        status(
            400,
            h.post("/v1/logs", pb, Some("gzip"), gzip(&vec![0; (16 << 20) + 1]))
                .await
        ),
        (3, "request body is too large".into())
    );
    assert_eq!(h.take_events(), []);

    let rsp = reqwest::Client::new()
        .post(format!("http://{}/v1/traces", h.http))
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(rsp.status().as_u16(), 404);
}

#[tokio::test]
async fn allowlisted_metric_data_points_become_events() {
    let h = Harness::start().await;
    let point = |value: i64| NumberDataPoint {
        start_time_unix_nano: 1,
        time_unix_nano: 2_000_000_003,
        value: Some(number_data_point::Value::AsInt(value)),
        ..Default::default()
    };
    let sum = |name: &str, points: Vec<NumberDataPoint>| Metric {
        name: name.into(),
        data: Some(Data::Sum(Sum {
            data_points: points,
            aggregation_temporality: 1,
            is_monotonic: true,
        })),
        ..Default::default()
    };
    let req = ExportMetricsServiceRequest {
        resource_metrics: vec![
            ResourceMetrics {
                resource: Some(Resource {
                    attributes: vec![string("service.instance.id", PROCESS_ID)],
                    ..Default::default()
                }),
                scope_metrics: vec![ScopeMetrics {
                    metrics: vec![
                        sum("eth.cl.gossip.io", vec![point(1 << 53), point((1 << 53) + 1)]),
                        sum("process.cpu.time", vec![point(1)]),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            },
            ResourceMetrics {
                scope_metrics: vec![ScopeMetrics {
                    metrics: vec![sum("eth.cl.gossip.io", vec![point(1)])],
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
    };
    let rsp = MetricsServiceClient::connect(format!("http://{}", h.grpc))
        .await
        .unwrap()
        .export(req)
        .await
        .unwrap()
        .into_inner();
    let p = rsp.partial_success.unwrap();
    assert_eq!(p.rejected_data_points, 1);
    assert!(
        p.error_message.contains("service.instance.id"),
        "{}",
        p.error_message
    );
    let events = h.take_events();
    assert_eq!(events.len(), 2);
    for event in &events {
        let e = event.event.as_ref().unwrap();
        assert_eq!(e.name, Name::OtelMetricsSum as i32);
        assert_eq!(e.date_time.map(|t| (t.seconds, t.nanos)), Some((2, 3)));
    }
}

#[tokio::test]
async fn optional_traffic_coverage_keeps_presence_status_and_method_order() {
    let h = Harness::start().await;
    let fixtures: Vec<Json> =
        serde_json::from_str(include_str!("otlp/cl/bandwidth-examples-05.json")).unwrap();
    let [legacy, extended] = fixtures.as_slice() else {
        panic!("expected two bandwidth examples");
    };
    let mut client = h.logs().await;
    client.export(logs_request(legacy)).await.unwrap();
    let EventData::OtelClTrafficContext(legacy) = h.take_events().pop().unwrap().data.unwrap() else {
        panic!("expected a typed traffic context");
    };
    assert!(legacy.stream_io.is_none() && legacy.rpc_io.is_none());

    let mut stream_only = extended.clone();
    stream_only["data"].as_object_mut().unwrap().remove("rpc_io");
    let mut rpc_only = extended.clone();
    rpc_only["data"].as_object_mut().unwrap().remove("stream_io");
    for (record, stream, rpc) in [
        (extended, true, true),
        (&stream_only, true, false),
        (&rpc_only, false, true),
    ] {
        let req = logs_request(record);
        let (status, body) = h
            .post("/v1/logs", "application/x-protobuf", None, req.encode_to_vec())
            .await;
        assert_eq!(status, 200, "{body:?}");
        let event = h.take_events().pop().unwrap();
        let replay = DecoratedEvent::decode(event.encode_to_vec().as_slice()).unwrap();
        assert_eq!(event, replay);
        let Some(EventData::OtelClTrafficContext(context)) = replay.data else {
            panic!("expected a typed traffic context");
        };
        assert_eq!(context.stream_io.is_some(), stream);
        assert_eq!(context.rpc_io.is_some(), rpc);
        if let Some(stream) = context.stream_io {
            assert_eq!(stream.rx.unwrap().status, "observed");
            assert_eq!(stream.tx.unwrap().status, "not_exposed");
        }
        if let Some(rpc) = context.rpc_io {
            assert_eq!(rpc.rx.unwrap().dispatch_before_hook, "mux receive buffer");
            let [columns, light] = rpc.methods.as_slice() else {
                panic!("expected the two declared methods");
            };
            assert_eq!(columns.method, "data_column_sidecars_by_root");
            assert_eq!(light.method, "light_client_bootstrap");
            assert_eq!(light.rx, "not_exposed");
            assert_eq!(light.tx, "not_applicable");
        }
    }

    let method = extended["data"]["rpc_io"]["methods"][0].clone();
    for (pointer, replacement, rejected_path) in [
        ("/schema_version", json!("eth.telemetry/0.4"), "unknown field"),
        ("/data/stream_io/rx", json!({}), "stream_io.rx.status"),
        (
            "/data/stream_io/tx/status",
            json!("unsupported"),
            "stream_io.tx.status",
        ),
        (
            "/data/rpc_io/rx",
            json!({"hook": "read"}),
            "rpc_io.rx.dispatch_before_hook",
        ),
        ("/data/rpc_io/tx/hook", json!("é".repeat(257)), "rpc_io.tx.hook"),
        ("/data/rpc_io/methods", json!([]), "rpc_io.methods"),
        (
            "/data/rpc_io/methods",
            json!(vec![method.clone(); 18]),
            "rpc_io.methods",
        ),
        (
            "/data/rpc_io/methods",
            json!([method.clone(), method]),
            "duplicate Req/Resp method",
        ),
        (
            "/data/rpc_io/methods/0/method",
            json!("status/2"),
            "rpc_io.methods.0.method",
        ),
        (
            "/data/rpc_io/methods/0/tx",
            json!("unknown"),
            "rpc_io.methods.0.tx",
        ),
    ] {
        let mut invalid = extended.clone();
        *invalid.pointer_mut(pointer).unwrap() = replacement;
        let resp = client.export(logs_request(&invalid)).await.unwrap().into_inner();
        let rejection = resp.partial_success.unwrap();
        assert_eq!(rejection.rejected_log_records, 1, "{pointer}");
        assert!(
            rejection.error_message.contains(rejected_path),
            "{pointer}: {}",
            rejection.error_message
        );
        assert_eq!(h.take_events(), []);
    }
}

#[tokio::test]
async fn p2p_byte_points_keep_exact_integers_as_generic_sums() {
    const STREAM: &str = "eth.cl.p2p.stream.io";
    const RPC: &str = "eth.cl.p2p.rpc.io";
    const DIRECTION: &str = "network.io.direction";
    const METHOD: &str = "eth.cl.p2p.rpc.method";
    const START: u64 = 1_800_000_000_000_000_001;
    const END: u64 = START + 100_000_007;

    let h = Harness::with_metric_prefixes(&[STREAM, RPC]).await;
    let point = |attrs, value| NumberDataPoint {
        attributes: attrs,
        start_time_unix_nano: START,
        time_unix_nano: END,
        value: Some(number_data_point::Value::AsInt(value)),
        ..Default::default()
    };
    let sum_metric = |name: &str, data_points| Metric {
        name: name.into(),
        unit: "By".into(),
        data: Some(Data::Sum(Sum {
            data_points,
            aggregation_temporality: AggregationTemporality::Cumulative as i32,
            is_monotonic: true,
        })),
        ..Default::default()
    };

    let rx = || vec![string(DIRECTION, "receive")];
    let rpc = |method| vec![string(METHOD, method), string(DIRECTION, "transmit")];
    let missing = NumberDataPoint {
        flags: DataPointFlags::NoRecordedValueMask as u32,
        value: None,
        ..point(rx(), 0)
    };
    let stream = sum_metric(STREAM, vec![point(rx(), 0), missing]);
    let mut req_resp = sum_metric(
        RPC,
        vec![
            point(rpc("data_column_sidecars_by_root"), (1 << 53) + 1),
            point(rpc("light_client_updates_by_range"), i64::MAX),
        ],
    );
    let Some(Data::Sum(rpc_sum)) = &mut req_resp.data else {
        unreachable!()
    };
    rpc_sum.data_points[1].attributes.reverse();
    let req = ExportMetricsServiceRequest {
        resource_metrics: vec![ResourceMetrics {
            resource: Some(Resource {
                attributes: vec![
                    string("service.instance.id", PROCESS_ID),
                    string("service.name", "lighthouse-bn"),
                    string("eth.node.id", "emitter"),
                ],
                ..Default::default()
            }),
            scope_metrics: vec![ScopeMetrics {
                scope: Some(InstrumentationScope {
                    name: "lighthouse.eth.telemetry".into(),
                    ..Default::default()
                }),
                metrics: vec![
                    stream,
                    req_resp,
                    sum_metric("eth.cl.p2p.unregistered.io", vec![point(rx(), 1)]),
                ],
                ..Default::default()
            }],
            ..Default::default()
        }],
    };

    let response = MetricsServiceClient::connect(format!("http://{}", h.grpc))
        .await
        .unwrap()
        .export(req.clone())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        response
            .partial_success
            .as_ref()
            .map_or(0, |p| p.rejected_data_points),
        0
    );

    let (code, body) = h
        .post("/v1/metrics", "application/x-protobuf", None, req.encode_to_vec())
        .await;
    assert_eq!(code, 200);
    assert_eq!(
        ExportMetricsServiceResponse::decode(body.as_slice()).unwrap(),
        response
    );

    let events = h.take_events();
    assert_eq!(events.len(), 8);
    for (index, event) in events.into_iter().enumerate() {
        let event = DecoratedEvent::decode(event.encode_to_vec().as_slice()).unwrap();
        let Some(EventData::OtelMetricsSum(point)) = event.data else {
            panic!("expected a generic Sum event");
        };
        assert_eq!(point.aggregation_temporality, "cumulative");
        assert!(point.is_monotonic);
        let metric = point.metric.unwrap();
        assert_eq!(metric.node_id, "emitter");
        assert_eq!(metric.service_name, "lighthouse-bn");
        assert_eq!(metric.process_id, PROCESS_ID);
        assert_eq!(metric.scope_name, "lighthouse.eth.telemetry");
        assert_eq!(metric.start_time_unix_ns.unwrap().value, START);
        assert_eq!(metric.time_unix_ns.unwrap().value, END);
        match index % 4 {
            0 => assert_eq!(point.value, Some(sum::Value::AsInt(0))),
            1 => {
                assert_eq!(point.value, None);
                assert_eq!(metric.flags, DataPointFlags::NoRecordedValueMask as u32);
            }
            2 => {
                assert_eq!(point.value, Some(sum::Value::AsInt((1 << 53) + 1)));
                assert_eq!(metric.attributes[METHOD], "data_column_sidecars_by_root");
            }
            _ => {
                assert_eq!(point.value, Some(sum::Value::AsInt(i64::MAX)));
                assert_eq!(metric.attributes[METHOD], "light_client_updates_by_range");
            }
        }
    }
}

fn wire06_fixture(name: &str, matches: impl Fn(&Json) -> bool) -> Json {
    fixtures()
        .into_iter()
        .find(|(_, record, invalid)| {
            !invalid
                && record["schema_version"] == "eth.telemetry/0.6"
                && record["event_name"] == name
                && matches(&record["data"])
        })
        .unwrap()
        .1
}

#[tokio::test]
async fn wire06_waggle_receive_keeps_exact_points_and_progress_presence() {
    use opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceResponse;

    let h = Harness::start().await;
    let mut client = h.logs().await;
    let mut complete = wire06_fixture("pq.aggregate_received", |data| {
        data["message"]["transport"] == "waggle"
    });
    let mut incomplete = wire06_fixture("pq.aggregate_receive_incomplete", |_| true);
    let complete_data = &mut complete["data"];
    let ready_ns = complete_data["reconstruction_ready"]["mono_ns"]
        .as_str()
        .unwrap()
        .parse::<u64>()
        .unwrap()
        + 999;
    complete_data["reconstruction_ready"]["mono_ns"] = json!(ready_ns.to_string());
    let req = logs_request(&complete);
    let complete_data = &complete["data"];
    let (code, body) = h
        .post("/v1/logs", "application/x-protobuf", None, req.encode_to_vec())
        .await;
    assert_eq!(code, 200);
    assert_eq!(
        ExportLogsServiceResponse::decode(body.as_slice())
            .unwrap()
            .partial_success,
        None
    );
    let event = h.take_events().pop().unwrap();
    let event = DecoratedEvent::decode(event.encode_to_vec().as_slice()).unwrap();
    let Some(EventData::OtelPqAggregateReceived(receipt)) = event.data else {
        panic!("expected a complete receipt");
    };
    let message = receipt.message.unwrap();
    assert_eq!(message.transport, "waggle");
    assert_eq!(
        message.woof_header_root,
        complete_data["message"]["woof_header_root"]
    );
    assert_eq!(
        message.slot.unwrap().value,
        complete_data["message"]["slot"].as_u64().unwrap()
    );
    assert_eq!(
        message.aggregator_index.unwrap().value,
        complete_data["message"]["aggregator_index"].as_u64().unwrap()
    );
    assert_ne!(receipt.tracking, receipt.attempt);
    assert_eq!(
        receipt
            .reconstruction_ready
            .unwrap()
            .time
            .unwrap()
            .mono_ns
            .unwrap()
            .value,
        ready_ns
    );
    let progress = receipt.waggle_progress.unwrap();
    assert_eq!(progress.format, "woof_all_64_v1");
    assert_eq!(
        progress.piece_offsets_us,
        serde_json::from_value::<Vec<u32>>(complete_data["waggle_progress"]["piece_offsets_us"].clone())
            .unwrap()
    );

    let data = &mut incomplete["data"];
    data["outcome"] = json!("expired");
    data["reason"] = json!("timeout");
    data["reconstruction_ready"] = json!({"missing": "not_reached"});
    data["waggle_progress"]["header_ready"] = json!({"missing": "not_exposed"});
    data["waggle_progress"]["first_valid_piece"] = json!({"missing": "not_reached"});
    data["waggle_progress"]["piece_offsets_us"] = json!(vec![u32::MAX; 64]);
    let req = logs_request(&incomplete);
    assert_eq!(
        client.export(req).await.unwrap().into_inner().partial_success,
        None
    );
    let Some(EventData::OtelPqAggregateReceiveIncomplete(end)) = h.take_events().pop().unwrap().data else {
        panic!("expected native terminal incomplete receive");
    };
    assert_eq!(end.reason, "timeout");
    assert_eq!(end.reconstruction_ready.unwrap().missing, "not_reached");
    let progress = end.waggle_progress.unwrap();
    assert_eq!(progress.piece_offsets_us, vec![u32::MAX; 64]);
    assert_eq!(progress.header_ready.unwrap().missing, "not_exposed");

    incomplete["data"]
        .as_object_mut()
        .unwrap()
        .remove("waggle_progress");
    let req = logs_request(&incomplete);
    assert_eq!(
        client.export(req).await.unwrap().into_inner().partial_success,
        None
    );
    let Some(EventData::OtelPqAggregateReceiveIncomplete(end)) = h.take_events().pop().unwrap().data else {
        panic!("expected native terminal incomplete receive without a progress attachment");
    };
    assert!(end.waggle_progress.is_none());
}

#[tokio::test]
async fn wire06_routes_mixed_versions_and_rejects_malformed_typed_payloads() {
    let h = Harness::start().await;
    let mut client = h.logs().await;
    let complete = wire06_fixture("pq.aggregate_received", |data| {
        data["message"]["transport"] == "waggle"
    });
    let incomplete = wire06_fixture("pq.aggregate_receive_incomplete", |_| true);
    let context = wire06_fixture("pq.context", |data| {
        data["aggregate_transports"].get("waggle").is_some()
    });
    let traffic = wire06_fixture("eth.cl.traffic_context", |data| data.get("waggle_io").is_some());
    let mut invalid = Vec::new();

    let mut old_message = complete.clone();
    old_message["data"]["message"] = json!({"topic": "/example", "gossip_id": "0x01"});
    invalid.push(old_message);

    let mut partial_ready = complete.clone();
    partial_ready["data"]["waggle_progress"]["piece_offsets_us"][4] = json!(u32::MAX);
    invalid.push(partial_ready);
    let mut inaccurate_ready = complete.clone();
    inaccurate_ready["data"]["waggle_progress"]["piece_offsets_us"] = json!(vec![0; 64]);
    invalid.push(inaccurate_ready);
    let mut overflow = incomplete.clone();
    overflow["data"]["waggle_progress"]["piece_offsets_us"][4] = json!(u64::from(u32::MAX) + 1);
    invalid.push(overflow);

    let mut invalid_terminal = incomplete.clone();
    invalid_terminal["data"]["reason"] = json!("evicted");
    invalid.push(invalid_terminal);
    let mut invalid_rule = context.clone();
    invalid_rule["data"]["aggregate_transports"]["waggle"]["identity_rule"] = json!("local-name");
    invalid.push(invalid_rule);
    let mut invalid_waggle_io = traffic.clone();
    invalid_waggle_io["data"]["waggle_io"]["category"] = json!("attestation");
    invalid.push(invalid_waggle_io);
    let mut traffic_wrong_version = traffic.clone();
    traffic_wrong_version["schema_version"] = json!("eth.telemetry/0.5");
    invalid.push(traffic_wrong_version);

    let mut future = complete.clone();
    future["schema_version"] = json!("eth.telemetry/0.7");
    let legacy = fixtures()
        .into_iter()
        .find(|(_, record, invalid)| {
            !invalid
                && record["schema_version"] == "eth.telemetry/0.5"
                && record["event_name"] == "pq.aggregate_received"
        })
        .unwrap()
        .1;

    let mut req = ExportLogsServiceRequest::default();
    for record in [&complete, &incomplete, &future, &legacy]
        .into_iter()
        .chain(invalid.iter())
        .chain([&context, &traffic])
    {
        req.resource_logs.extend(logs_request(record).resource_logs);
    }
    let rsp = client.export(req).await.unwrap().into_inner();
    assert_eq!(
        rsp.partial_success.unwrap().rejected_log_records,
        invalid.len() as i64
    );
    let events = h.take_events();
    assert_eq!(events.len(), 5);
    assert!(matches!(
        events[1].data,
        Some(EventData::OtelPqAggregateReceiveIncomplete(_))
    ));
    let Some(EventData::OtelPqAggregateReceived(legacy)) = &events[2].data else {
        panic!("expected a legacy receipt");
    };
    assert_eq!(
        legacy.envelope.as_ref().unwrap().schema_version,
        "eth.telemetry/0.5"
    );
    let message = legacy.message.as_ref().unwrap();
    assert_ne!(message.gossip_id, "");
    assert_eq!(message.transport, "");
    let Some(EventData::OtelPqContext(context)) = &events[3].data else {
        panic!("expected the later PQ context");
    };
    let waggle = context
        .aggregate_transports
        .as_ref()
        .unwrap()
        .waggle
        .as_ref()
        .unwrap();
    assert_eq!(waggle.identity_rule, "woof-aggregate-id-v1");
    assert_eq!(
        waggle
            .dissemination_policy
            .as_ref()
            .unwrap()
            .request_delay_ms
            .as_ref()
            .unwrap()
            .value,
        100
    );
    let Some(EventData::OtelClTrafficContext(traffic)) = &events[4].data else {
        panic!("expected the traffic context");
    };
    assert_eq!(traffic.waggle_io.as_ref().unwrap().category, "aggregate");
}

#[tokio::test]
async fn waggle_byte_and_entry_counters_keep_exact_integer_sums() {
    const BYTES: &str = "eth.cl.waggle.io";
    const ENTRIES: &str = "eth.cl.waggle.messages";
    const START: u64 = 1_800_000_000_000_000_009;
    const END: u64 = START + 100_000_011;
    let h = Harness::with_metric_prefixes(&[BYTES, ENTRIES]).await;
    let directions = ["receive", "transmit"];
    let components = ["pieces", "pieces_metadata", "object_id"];
    let point = |direction, component: Option<&str>, value| {
        let mut attributes = vec![
            string("eth.cl.waggle.category", "aggregate"),
            string("network.io.direction", direction),
        ];
        if let Some(component) = component {
            attributes.push(string("eth.cl.waggle.component", component));
        }
        NumberDataPoint {
            attributes,
            start_time_unix_nano: START,
            time_unix_nano: END,
            value: Some(number_data_point::Value::AsInt(value)),
            ..Default::default()
        }
    };
    let sum = |name: &str, unit: &str, data_points| Metric {
        name: name.into(),
        unit: unit.into(),
        data: Some(Data::Sum(Sum {
            data_points,
            aggregation_temporality: AggregationTemporality::Cumulative as i32,
            is_monotonic: true,
        })),
        ..Default::default()
    };
    let counts = [0, (1 << 53) + 1, i64::MAX];
    let bytes = directions
        .into_iter()
        .flat_map(|direction| {
            components
                .into_iter()
                .zip(counts)
                .map(move |(component, value)| point(direction, Some(component), value))
        })
        .collect();
    let entries = directions
        .into_iter()
        .map(|direction| point(direction, None, 5))
        .collect();
    let req = ExportMetricsServiceRequest {
        resource_metrics: vec![ResourceMetrics {
            resource: Some(Resource {
                attributes: vec![
                    string("service.instance.id", PROCESS_ID),
                    string("service.name", "lighthouse-bn"),
                    string("eth.node.id", "emitter"),
                ],
                ..Default::default()
            }),
            scope_metrics: vec![ScopeMetrics {
                scope: Some(InstrumentationScope {
                    name: "lighthouse.eth.telemetry".into(),
                    ..Default::default()
                }),
                metrics: vec![sum(BYTES, "By", bytes), sum(ENTRIES, "{message}", entries)],
                ..Default::default()
            }],
            ..Default::default()
        }],
    };
    let (code, body) = h
        .post("/v1/metrics", "application/x-protobuf", None, req.encode_to_vec())
        .await;
    assert_eq!(code, 200);
    assert!(
        ExportMetricsServiceResponse::decode(body.as_slice())
            .unwrap()
            .partial_success
            .is_none()
    );
    let events = h.take_events();
    assert_eq!(events.len(), 8);
    for (index, event) in events.into_iter().enumerate() {
        let event = DecoratedEvent::decode(event.encode_to_vec().as_slice()).unwrap();
        let Some(EventData::OtelMetricsSum(point)) = event.data else {
            panic!("expected a generic Sum event");
        };
        let metric = point.metric.unwrap();
        assert!(point.is_monotonic);
        assert_eq!(point.aggregation_temporality, "cumulative");
        assert_eq!(metric.process_id, PROCESS_ID);
        assert_eq!(metric.start_time_unix_ns.unwrap().value, START);
        assert_eq!(metric.time_unix_ns.unwrap().value, END);
        assert_eq!(metric.attributes["eth.cl.waggle.category"], "aggregate");
        if index < 6 {
            assert_eq!(metric.name, BYTES);
            assert_eq!(metric.unit, "By");
            assert_eq!(metric.attributes["network.io.direction"], directions[index / 3]);
            assert_eq!(
                metric.attributes["eth.cl.waggle.component"],
                components[index % 3]
            );
            assert_eq!(point.value, Some(sum::Value::AsInt(counts[index % 3])));
        } else {
            assert_eq!(metric.name, ENTRIES);
            assert_eq!(metric.unit, "{message}");
            assert_eq!(metric.attributes["network.io.direction"], directions[index - 6]);
            assert!(!metric.attributes.contains_key("eth.cl.waggle.component"));
            assert_eq!(point.value, Some(sum::Value::AsInt(5)));
        }
    }
}

#[tokio::test]
async fn wire06_retry_digest_uses_source_payload_and_ignores_map_order_and_observer_fields() {
    let harness = Harness::start().await;
    let mut client = harness.logs().await;
    let mut fixture = wire06_fixture("pq.context", |data| {
        data["aggregate_transports"].get("waggle").is_some()
    });
    let mut request = logs_request(&fixture);
    let original = &request.resource_logs[0].scope_logs[0].log_records[0];
    let mut retry = original.clone();
    retry.attributes.reverse();
    for attribute in &mut retry.attributes {
        if let Some(Value::KvlistValue(map)) = attribute.value.as_mut().and_then(|value| value.value.as_mut())
        {
            map.values.reverse();
        }
    }
    retry.observed_time_unix_nano = retry.time_unix_nano + 12;
    retry.body = string("display", "retry display").value;

    fixture["data"]["aggregate_transports"]["waggle"]["dissemination_policy"]["push_phase_ms"] = json!(0);
    request.resource_logs[0].scope_logs[0]
        .log_records
        .extend([retry, log_record(&fixture)]);
    assert_eq!(
        client.export(request).await.unwrap().into_inner().partial_success,
        None
    );
    let digests: Vec<_> = harness
        .take_events()
        .into_iter()
        .map(|event| {
            let Some(EventData::OtelPqContext(context)) = event.data else {
                panic!("expected a PQ context");
            };
            context.envelope.unwrap().record_digest
        })
        .collect();
    assert_eq!(digests.len(), 3);
    assert_eq!(digests[0].len(), 64);
    assert_eq!(digests[0], digests[1]);
    assert_ne!(digests[0], digests[2]);
}

#[tokio::test]
async fn wire06_publication_keeps_actual_native_disposition_and_independent_dispatch() {
    let harness = Harness::start().await;
    let mut client = harness.logs().await;
    let original = wire06_fixture("pq.aggregate_publication", |data| {
        data["message"]["transport"] == "waggle"
    });
    let mut suppressed = original.clone();
    let data = &mut suppressed["data"];
    data["result"]["outcome"] = json!("suppressed");
    data["result"]["reason"] = json!("stale");
    data["origin_dispatch"] = json!({"missing": "not_reached"});
    let mut no_topic = original.clone();
    let data = &mut no_topic["data"];
    data["message"] =
        json!({"topic": data["message"]["topic"], "transport": "waggle", "missing": "not_created"});
    data["result"]["outcome"] = json!("failed");
    data["result"]["stage"] = json!("local");
    data["result"]["reason"] = json!("no_topic");
    data["invoked"] = json!({"missing": "not_reached"});
    data["origin_dispatch"] = json!({"missing": "not_reached"});
    data["handoff_admission"] =
        json!({"outcome": "rejected", "at": {"missing": "not_exposed"}, "reason": "other"});
    let mut accepted_without_dispatch = original.clone();
    accepted_without_dispatch["data"]["closed"]["cause"] = json!("expired");
    accepted_without_dispatch["data"]["origin_dispatch"] = json!({"missing": "not_exposed"});
    let mut request = ExportLogsServiceRequest::default();
    for record in [&original, &suppressed, &no_topic, &accepted_without_dispatch] {
        request.resource_logs.extend(logs_request(record).resource_logs);
    }
    assert_eq!(
        client.export(request).await.unwrap().into_inner().partial_success,
        None
    );
    let events = harness.take_events();
    assert_eq!(events.len(), 4);
    let publications: Vec<_> = events
        .into_iter()
        .map(|event| {
            let Some(EventData::OtelPqAggregatePublication(publication)) = event.data else {
                panic!("expected a publication");
            };
            publication
        })
        .collect();
    assert!(publications[0].origin_dispatch.as_ref().unwrap().time.is_some());
    assert_eq!(publications[1].result.as_ref().unwrap().reason, "stale");
    assert_eq!(
        publications[1].origin_dispatch.as_ref().unwrap().missing,
        "not_reached"
    );
    assert_eq!(publications[2].result.as_ref().unwrap().reason, "no_topic");
    assert_eq!(publications[2].message.as_ref().unwrap().missing, "not_created");
    assert_eq!(
        publications[2].handoff_admission.as_ref().unwrap().outcome,
        "rejected"
    );
    assert_eq!(publications[3].closed.as_ref().unwrap().cause, "expired");
    assert_eq!(
        publications[3].origin_dispatch.as_ref().unwrap().missing,
        "not_exposed"
    );
}

#[tokio::test]
async fn wire06_rejects_valueless_attributes_but_keeps_explicit_zero() {
    let h = Harness::start().await;
    let mut client = h.logs().await;
    let complete = wire06_fixture("pq.aggregate_received", |data| {
        data["message"]["transport"] == "waggle"
    });
    for (key, nested) in [
        ("pq.tracking", None),
        ("pq.message", Some("slot")),
        ("pq.reconstruction_ready", None),
        ("pq.waggle_progress", None),
        ("eth.telemetry.event_seq", None),
    ] {
        for empty_value in [None, Some(AnyValue::default())] {
            let mut request = logs_request(&complete);
            let attribute = request.resource_logs[0].scope_logs[0].log_records[0]
                .attributes
                .iter_mut()
                .find(|entry| entry.key == key)
                .unwrap();
            let target = if let Some(nested) = nested {
                let Some(Value::KvlistValue(map)) = attribute.value.as_mut().unwrap().value.as_mut() else {
                    panic!("expected a nested map");
                };
                map.values.iter_mut().find(|entry| entry.key == nested).unwrap()
            } else {
                attribute
            };
            target.value = empty_value;
            let reply = client.export(request).await.unwrap().into_inner();
            let rejected = reply.partial_success.expect("malformed record must be rejected");
            assert_eq!(rejected.rejected_log_records, 1, "{key} {nested:?}");
            assert!(
                rejected.error_message.contains("field has no value"),
                "{rejected:?}"
            );
            assert!(h.take_events().is_empty(), "{key} {nested:?}");
        }
    }
    let mut zero = complete.clone();
    zero["event_seq"] = json!(0);
    zero["data"]["message"]["slot"] = json!(0);
    let response = client.export(logs_request(&zero)).await.unwrap().into_inner();
    assert_eq!(response.partial_success, None);
    let Some(EventData::OtelPqAggregateReceived(receipt)) = h.take_events().pop().unwrap().data else {
        panic!("expected a receipt");
    };
    assert_eq!(receipt.envelope.unwrap().event_seq.unwrap().value, 0);
    assert_eq!(receipt.message.unwrap().slot.unwrap().value, 0);
}

fn protocol_bandwidth_fixture() -> Json {
    serde_json::from_str(include_str!("otlp/cl/bandwidth-protocol-06.json")).unwrap()
}

fn append_log(request: &mut ExportLogsServiceRequest, record: &Json) {
    request.resource_logs.extend(logs_request(record).resource_logs);
}

#[tokio::test]
async fn protocol_bandwidth_context_and_object_windows_keep_sparse_coverage() {
    let h = Harness::start().await;
    let f = protocol_bandwidth_fixture();
    let legacy = wire06_fixture("eth.cl.traffic_context", |data| data.get("waggle_io").is_some());
    let mut context = legacy.clone();
    let records = f["object_records"].as_array().unwrap();
    for field in ["process_id", "context_id", "node_id", "service_name", "mode"] {
        context[field] = records[0][field].clone();
    }
    context["event_seq"] = json!(24);
    context["data"]["protocol_io"] = f["protocol_io"].clone();

    let mut backward = records[7].clone();
    backward["event_seq"] = json!(22);
    backward["timestamp_unix_ns"] = json!("1800000117000000123");
    backward["data"]["clock_uncertain_since_unix_ns"] = json!("0");
    backward["data"]["seal"]
        .as_object_mut()
        .unwrap()
        .remove("capture_lost_bytes");
    let mut max = records[0].clone();
    max["event_seq"] = json!(23);
    let rows = max["data"]["batch"]["rows"].as_array_mut().unwrap();
    rows.truncate(1);
    rows[0]["bytes"] = json!({"data_bytes": i64::MAX, "control_bytes": 0, "framing_bytes": 0});

    let mut conflict = records[0].clone();
    conflict["data"]["batch"]["rows"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let mut retry = log_record(&records[0]);
    retry.attributes.reverse();

    let mut request = ExportLogsServiceRequest::default();
    for record in records.iter().rev() {
        append_log(&mut request, record);
    }
    append_log(&mut request, &backward);
    append_log(&mut request, &max);
    append_log(&mut request, &conflict);
    let mut retry_request = logs_request(&records[0]);
    retry_request.resource_logs[0].scope_logs[0].log_records[0] = retry;
    request.resource_logs.extend(retry_request.resource_logs);
    append_log(&mut request, &legacy);
    append_log(&mut request, &context);

    let response = h.logs().await.export(request).await.unwrap().into_inner();
    assert!(
        response.partial_success.is_none(),
        "{:?}",
        response.partial_success
    );
    let events = h.take_events();
    let data: Vec<_> = events.into_iter().map(|e| e.data.unwrap()).collect();
    let EventData::OtelClTrafficContext(legacy) = &data[14] else {
        panic!("expected original wire 0.6 context");
    };
    assert!(legacy.protocol_io.is_none());
    let EventData::OtelClTrafficContext(context) = &data[15] else {
        panic!("expected extended wire 0.6 context");
    };
    let protocol = context.protocol_io.as_ref().unwrap();
    assert_eq!(
        protocol.gossipsub_negotiated_ids,
        ["/meshsub/1.3.0", "/meshsub/1.2.0"]
    );
    assert_eq!(protocol.waggle_negotiated_ids, ["/waggle/1.0"]);
    assert!(
        protocol
            .categories
            .iter()
            .any(|c| c.category == "ptc" && c.status == "observed")
    );
    let waggle_tx = protocol
        .directions
        .iter()
        .find(|d| d.protocol == "waggle" && d.direction == "transmit")
        .unwrap();
    assert!(waggle_tx.partition.is_none());
    assert!(waggle_tx.id_topic_resolution.is_none());
    assert_eq!(
        waggle_tx
            .objects
            .as_ref()
            .unwrap()
            .max_rows_per_window
            .as_ref()
            .unwrap()
            .value,
        128
    );
    assert!(protocol.object_kinds.iter().any(|k| {
        k.protocol == "waggle"
            && k.direction == "transmit"
            && k.kind == "aggregate"
            && k.owned_frames == "observed"
            && k.reference_control == "not_applicable"
    }));

    let object = |index: usize| {
        let EventData::OtelClTrafficObjectBytes(record) = &data[index] else {
            panic!("expected native object-byte event");
        };
        record
    };
    let source = object(9);
    let batch = source.batch.as_ref().unwrap();
    assert_eq!(batch.index.as_ref().unwrap().value, 0);
    assert_eq!(batch.rows.len(), 3);
    assert!(batch.rows[0].alias.is_none());
    assert_eq!(
        batch.rows[0]
            .bytes
            .as_ref()
            .unwrap()
            .data_bytes
            .as_ref()
            .unwrap()
            .value,
        (1 << 53) + 1
    );
    assert_eq!(
        object(11).batch.as_ref().unwrap().rows[0]
            .bytes
            .as_ref()
            .unwrap()
            .data_bytes
            .as_ref()
            .unwrap()
            .value,
        i64::MAX
    );
    let source_digest = &source.envelope.as_ref().unwrap().record_digest;
    assert_eq!(
        &object(13).envelope.as_ref().unwrap().record_digest,
        source_digest
    );
    assert_ne!(
        &object(12).envelope.as_ref().unwrap().record_digest,
        source_digest
    );
    assert_eq!(
        object(12).batch.as_ref().unwrap().rows[2].native_id,
        batch.rows[0].native_id
    );
    let alias_only = &object(7).batch.as_ref().unwrap().rows[0];
    assert!(alias_only.bytes.is_none());
    assert!(alias_only.alias.is_some());
    assert_eq!(
        object(10).clock_uncertain_since_unix_ns.as_ref().unwrap().value,
        0
    );
    assert!(object(10).seal.as_ref().unwrap().capture_lost_bytes.is_none());
}

#[tokio::test]
async fn protocol_bandwidth_accepts_independent_caps_and_a_full_batch() {
    let h = Harness::start().await;
    let f = protocol_bandwidth_fixture();
    let context = wire06_fixture("eth.cl.traffic_context", |data| data.get("waggle_io").is_some());
    let gossip = &f["protocol_io"]["gossipsub"];
    let mut totals_only = context.clone();
    totals_only["event_seq"] = json!(60);
    totals_only["context_id"] = json!("protocol-totals-only");
    totals_only["data"]["protocol_io"] = json!({
        "gossipsub": {
            "negotiated_ids": gossip["negotiated_ids"],
            "tx": {"total": gossip["tx"]["total"]},
        },
    });

    let mut objects_only = context;
    objects_only["event_seq"] = json!(61);
    objects_only["context_id"] = json!("protocol-objects-only");
    let mut objects = gossip["tx"]["objects"].clone();
    objects["kinds"]["aggregate"]["reference_control"] = json!("observed");
    objects_only["data"]["protocol_io"] = json!({
        "gossipsub": {
            "negotiated_ids": gossip["negotiated_ids"],
            "tx": {
                "objects": objects,
                "id_topic_resolution": {"max_entries": 100, "max_age_ns": "10000000", "evidence": "explicit topic frame"},
            },
        },
    });

    let mut full_batch = f["object_records"][0].clone();
    let row = full_batch["data"]["batch"]["rows"][0].clone();
    full_batch["data"]["batch"]["index"] = json!(65535);
    full_batch["data"]["batch"]["rows"] = json!(
        (0..64)
            .map(|i| {
                let mut sample = row.clone();
                sample["native_id"] = json!(format!("0x{i:02x}"));
                sample
            })
            .collect::<Vec<_>>()
    );

    let mut request = ExportLogsServiceRequest::default();
    append_log(&mut request, &totals_only);
    append_log(&mut request, &objects_only);
    append_log(&mut request, &full_batch);
    let response = h.logs().await.export(request).await.unwrap().into_inner();
    assert!(
        response.partial_success.is_none(),
        "{:?}",
        response.partial_success
    );
    let mut events = h.take_events().into_iter().map(|e| e.data);
    let [
        Some(EventData::OtelClTrafficContext(totals)),
        Some(EventData::OtelClTrafficContext(objects)),
        Some(EventData::OtelClTrafficObjectBytes(full)),
    ] = std::array::from_fn(|_| events.next().flatten())
    else {
        panic!("expected two traffic contexts and a full object batch");
    };
    assert!(events.next().is_none());
    let totals = totals.protocol_io.unwrap();
    assert!(totals.directions[0].total.is_some());
    assert!(totals.directions[0].partition.is_none());
    assert_eq!(totals.object_kinds, []);
    let objects = objects.protocol_io.unwrap();
    assert!(objects.directions[0].total.is_none());
    assert!(objects.directions[0].partition.is_none());
    assert!(objects.directions[0].id_topic_resolution.is_some());
    assert!(
        objects
            .object_kinds
            .iter()
            .any(|k| k.kind == "aggregate" && k.reference_control == "observed")
    );
    let full = full.batch.unwrap();
    assert_eq!(full.index.unwrap().value, 65535);
    assert_eq!(full.rows.len(), 64);
    assert_eq!(full.rows[63].native_id, "0x3f");
}

#[tokio::test]
async fn protocol_bandwidth_rejects_malformed_records_independently() {
    let h = Harness::start().await;
    let f = protocol_bandwidth_fixture();
    let source = &f["object_records"][0];
    let mut request = logs_request(source);
    let mut append_bad = |changed: Json| {
        request.resource_logs[0].scope_logs[0]
            .log_records
            .push(log_record(&changed));
    };
    for value in [json!(-1), json!("9223372036854775807"), Json::Null] {
        let mut bad = source.clone();
        bad["data"]["batch"]["rows"][0]["bytes"]["data_bytes"] = value;
        append_bad(bad);
    }
    let mut bad = source.clone();
    bad["data"]["batch"]["rows"][0]["bytes"]["data_bytes"] = json!(i64::MAX);
    append_bad(bad);
    let mut bad = source.clone();
    bad["data"]["batch"]["rows"] = json!([]);
    append_bad(bad);
    let mut bad = source.clone();
    bad["data"]["batch"]["rows"] = json!(vec![source["data"]["batch"]["rows"][0].clone(); 65]);
    append_bad(bad);
    let mut bad = source.clone();
    bad["data"]["seal"] = f["object_records"][1]["data"]["seal"].clone();
    append_bad(bad);
    let mut bad = source.clone();
    bad["data"]["window_end_unix_ns"] = json!("1800000030000000001");
    append_bad(bad);
    let mut bad = f["object_records"][1].clone();
    bad["data"]["clock_uncertain_since_unix_ns"] = json!("0");
    append_bad(bad);
    let mut bad = f["object_records"][7].clone();
    bad["data"]["clock_uncertain_since_unix_ns"] = json!("1800000120000000001");
    append_bad(bad);
    let mut bad = f["object_records"][1].clone();
    bad["data"]["seal"]
        .as_object_mut()
        .unwrap()
        .remove("capture_lost_bytes");
    append_bad(bad);
    let mut bad = source.clone();
    bad["schema_version"] = json!("eth.telemetry/0.5");
    append_bad(bad);
    let mut bad = source.clone();
    bad["data"]["batch"]["rows"][1]["alias"]
        .as_object_mut()
        .unwrap()
        .remove("column_index");
    append_bad(bad);

    let mut bad_context = wire06_fixture("eth.cl.traffic_context", |data| data.get("waggle_io").is_some());
    bad_context["data"]["protocol_io"] = f["protocol_io"].clone();
    bad_context["data"]["protocol_io"]["gossipsub"]["tx"]["objects"]["kinds"]["aggregate"]["reference_control"] =
        json!("observed");
    append_log(&mut request, &bad_context);
    bad_context["data"]["protocol_io"] = f["protocol_io"].clone();
    bad_context["data"]["protocol_io"]["gossipsub"]["rx"]["total"]["status"] = json!("not_exposed");
    append_log(&mut request, &bad_context);
    bad_context["data"]["protocol_io"] = f["protocol_io"].clone();
    bad_context["data"]["protocol_io"]["waggle"]["negotiated_ids"] = json!(["/meshsub/1.3.0"]);
    append_log(&mut request, &bad_context);

    for protocols in [
        json!({}),
        json!({"gossipsub": {"negotiated_ids": ["/meshsub/1.3.0"], "rx": {}}}),
        json!({"gossipsub": {"negotiated_ids": ["/meshsub/1.3.0"], "rx": {
            "objects": {"kinds": {}}
        }}}),
    ] {
        bad_context["data"]["protocol_io"] = protocols;
        append_log(&mut request, &bad_context);
    }

    let response = h.logs().await.export(request).await.unwrap().into_inner();
    assert_eq!(response.partial_success.unwrap().rejected_log_records, 18);
    assert_eq!(h.take_events().len(), 1);
}

#[tokio::test]
async fn protocol_bandwidth_metrics_accept_the_fifty_closed_series() {
    const TOTAL: &str = "eth.cl.p2p.protocol.io";
    const TOPIC: &str = "eth.cl.p2p.protocol.topic.io";
    const REMAINDER: &str = "eth.cl.p2p.protocol.remainder.io";
    const START: u64 = 1_800_000_000_000_000_009;
    const END: u64 = START + 100_000_011;
    let h = Harness::with_metric_prefixes(&[TOTAL, TOPIC, REMAINDER]).await;
    let mut totals = Vec::new();
    let mut topics = Vec::new();
    let mut remainders = Vec::new();
    for protocol in ["gossipsub", "waggle"] {
        for direction in ["receive", "transmit"] {
            let mut point = NumberDataPoint {
                attributes: vec![
                    string("eth.cl.p2p.protocol.family", protocol),
                    string("network.io.direction", direction),
                ],
                start_time_unix_nano: START,
                time_unix_nano: END,
                value: Some(number_data_point::Value::AsInt((1 << 53) + 1)),
                ..Default::default()
            };
            totals.push(point.clone());
            point.value = Some(number_data_point::Value::AsInt(i64::MAX));
            for category in [
                "aggregate",
                "ptc",
                "proposer_preferences",
                "attestation",
                "beacon_block",
                "execution_payload_envelope",
                "data_availability",
                "other_cl_gossip",
            ]
            .into_iter()
            .take(if protocol == "waggle" { 1 } else { 8 })
            {
                let mut topical = point.clone();
                topical
                    .attributes
                    .push(string("eth.cl.p2p.protocol.category", category));
                topics.push(topical);
            }
            for reason in [
                "shared_framing",
                "unresolved_topic",
                "uncovered_topic",
                "protocol_control",
                "unknown_field",
                "unclassified_io",
                "capture_loss",
            ] {
                let mut remainder = point.clone();
                remainder
                    .attributes
                    .push(string("eth.cl.p2p.protocol.remainder", reason));
                remainders.push(remainder);
            }
        }
    }
    let mut missing = totals[0].clone();
    missing.value = None;
    missing.flags = DataPointFlags::NoRecordedValueMask as u32;
    totals.push(missing);
    let sum = |name: &str, points| Metric {
        name: name.into(),
        unit: "By".into(),
        data: Some(Data::Sum(Sum {
            data_points: points,
            aggregation_temporality: AggregationTemporality::Cumulative as i32,
            is_monotonic: true,
        })),
        ..Default::default()
    };
    let request = ExportMetricsServiceRequest {
        resource_metrics: vec![ResourceMetrics {
            resource: Some(Resource {
                attributes: vec![
                    string("service.instance.id", PROCESS_ID),
                    string("service.name", "lighthouse-bn"),
                    string("eth.node.id", "emitter"),
                ],
                ..Default::default()
            }),
            scope_metrics: vec![ScopeMetrics {
                scope: Some(InstrumentationScope {
                    name: "lighthouse.eth.telemetry".into(),
                    ..Default::default()
                }),
                metrics: vec![sum(TOTAL, totals), sum(TOPIC, topics), sum(REMAINDER, remainders)],
                ..Default::default()
            }],
            ..Default::default()
        }],
    };
    let (code, body) = h
        .post(
            "/v1/metrics",
            "application/x-protobuf",
            None,
            request.encode_to_vec(),
        )
        .await;
    assert_eq!(code, 200);
    let response = ExportMetricsServiceResponse::decode(body.as_slice()).unwrap();
    assert!(
        response.partial_success.is_none(),
        "{:?}",
        response.partial_success
    );
    let mut counts = std::collections::BTreeMap::new();
    for event in h.take_events() {
        let EventData::OtelMetricsSum(point) = event.data.unwrap() else {
            panic!("expected generic Sum event");
        };
        let metric = point.metric.unwrap();
        assert_eq!(metric.start_time_unix_ns.unwrap().value, START);
        assert_eq!(metric.time_unix_ns.unwrap().value, END);
        if metric.flags != 0 {
            assert!(point.value.is_none());
            continue;
        }
        *counts.entry(metric.name.clone()).or_insert(0) += 1;
        assert_eq!(
            point.value,
            Some(sum::Value::AsInt(if metric.name == TOTAL {
                (1 << 53) + 1
            } else {
                i64::MAX
            })),
        );
    }
    assert_eq!(
        counts,
        [(TOTAL.into(), 4), (TOPIC.into(), 18), (REMAINDER.into(), 28)].into()
    );
}

#[tokio::test]
async fn otlp_events_get_ids_unless_omitted() {
    let (_, record, _) = fixtures()
        .into_iter()
        .find(|(_, r, invalid)| {
            !invalid
                && converted(
                    r["event_name"].as_str().unwrap(),
                    r["schema_version"].as_str().unwrap(),
                )
        })
        .unwrap();
    let metrics = ExportMetricsServiceRequest {
        resource_metrics: vec![ResourceMetrics {
            resource: Some(Resource {
                attributes: vec![string("service.instance.id", PROCESS_ID)],
                ..Default::default()
            }),
            scope_metrics: vec![ScopeMetrics {
                metrics: vec![Metric {
                    name: "eth.cl.gossip.io".into(),
                    data: Some(Data::Sum(Sum {
                        data_points: (1..=2)
                            .map(|value| NumberDataPoint {
                                time_unix_nano: 2,
                                value: Some(number_data_point::Value::AsInt(value)),
                                ..Default::default()
                            })
                            .collect(),
                        aggregation_temporality: 2,
                        is_monotonic: true,
                    })),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }],
    };
    for omit_event_ids in [false, true] {
        let h = Harness::with_config(Config {
            enabled: true,
            grpc_addr: "127.0.0.1:0".into(),
            http_addr: "127.0.0.1:0".into(),
            metric_name_prefixes: vec!["eth.cl.gossip.".into()],
            omit_event_ids,
        })
        .await;
        h.logs().await.export(logs_request(&record)).await.unwrap();
        MetricsServiceClient::connect(format!("http://{}", h.grpc))
            .await
            .unwrap()
            .export(metrics.clone())
            .await
            .unwrap();
        let ids: Vec<String> = h.take_events().into_iter().map(|e| e.event.unwrap().id).collect();
        assert_eq!(ids.len(), 3, "omit_event_ids: {omit_event_ids}");
        if omit_event_ids {
            assert!(ids.iter().all(String::is_empty), "{ids:?}");
        } else {
            assert!(ids.iter().all(|id| uuid::Uuid::parse_str(id).is_ok()), "{ids:?}");
            assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), 3);
        }
    }
}

fn vote_fixtures() -> (Vec<Json>, Vec<Json>, Vec<Json>) {
    (
        serde_json::from_str(include_str!("otlp/cl/vote-ptc-06.json")).unwrap(),
        serde_json::from_str(include_str!("otlp/cl/vote-attestation-06.json")).unwrap(),
        serde_json::from_str(include_str!("otlp/cl/vote-legacy-06.json")).unwrap(),
    )
}

#[tokio::test]
async fn vote_profiles_preserve_late_observations_and_declared_policy() {
    let h = Harness::start().await;
    let (ptc, attestation, legacy) = vote_fixtures();
    let mut received = ptc[4].clone();
    let fork = received["data"]["object"]["fork_digest"].clone();
    received["timestamp_unix_ns"] = json!("1800000156000000813");
    received["data"]["received"]["unix_ns"] = received["timestamp_unix_ns"].clone();
    received["data"]["object"]["validator_index"] = json!("18446744073709551615");
    received["data"]["object"]["payload_present"] = json!(false);
    let mut conflict = received.clone();
    conflict["data"]["object"]["payload_present"] = json!(true);
    let mut empty_snapshot = attestation[6].clone();
    empty_snapshot["data"]["subnets"] = json!([]);
    let mut all_slots = ptc[2].clone();
    all_slots["data"]["ptc_sampling"]["slot_positions"] = json!((0..32).collect::<Vec<_>>());

    let mut early = ExportLogsServiceRequest::default();
    for record in [&received, &received, &conflict, &empty_snapshot, &attestation[8]] {
        append_log(&mut early, record);
    }
    let (status, body) = h
        .post("/v1/logs", "application/x-protobuf", None, early.encode_to_vec())
        .await;
    assert_eq!(status, 200);
    let response =
        opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceResponse::decode(body.as_slice())
            .unwrap();
    assert_eq!(response.partial_success, None);
    let events = h.take_events();
    let [first, retry, changed, snapshot, change] = events.as_slice() else {
        panic!("expected five observations before their contexts");
    };
    let (
        Some(EventData::OtelClObjectReceived(first)),
        Some(EventData::OtelClObjectReceived(retry)),
        Some(EventData::OtelClObjectReceived(changed)),
    ) = (&first.data, &retry.data, &changed.data)
    else {
        panic!("expected three PTC receipts");
    };
    let vote = first.object.as_ref().unwrap();
    assert_eq!(vote.slot.unwrap().value, 83);
    assert_eq!(vote.validator_index.unwrap().value, u64::MAX);
    assert!(!vote.payload_present.unwrap().value);
    assert_eq!(vote.fork_digest, fork.as_str().unwrap());
    assert_eq!(
        first.received.as_ref().unwrap().unix_ns.unwrap().value,
        1_800_000_156_000_000_813
    );
    let digest = &first.envelope.as_ref().unwrap().record_digest;
    assert_eq!(digest.len(), 64);
    assert_eq!(digest, &retry.envelope.as_ref().unwrap().record_digest);
    assert_ne!(digest, &changed.envelope.as_ref().unwrap().record_digest);
    let Some(EventData::OtelClAttestationSubscription(snapshot)) = &snapshot.data else {
        panic!("expected a subscription snapshot");
    };
    assert_eq!(snapshot.subscription_seq.unwrap().value, 0);
    assert_eq!(snapshot.subnets, Vec::<u32>::new());
    let Some(EventData::OtelClAttestationSubscription(change)) = &change.data else {
        panic!("expected a subscription change");
    };
    assert_eq!(change.operation, "unsubscribe");
    assert_eq!(change.subnets, [2]);

    let mut late = ExportLogsServiceRequest::default();
    for record in [&ptc[1], &all_slots, &attestation[1], &legacy[0], &legacy[1]] {
        append_log(&mut late, record);
    }
    let response = h.logs().await.export(late).await.unwrap().into_inner();
    assert_eq!(response.partial_success, None);
    let events = h.take_events();
    let contexts: Vec<_> = events
        .iter()
        .map(|e| match &e.data {
            Some(EventData::OtelClContext(context)) => context,
            _ => panic!("expected a vote context"),
        })
        .collect();
    let [ptc, all, explicit, undeclared, rotating] = contexts.as_slice() else {
        panic!("expected five contexts");
    };
    assert_eq!(
        first.envelope.as_ref().unwrap().context_id,
        ptc.envelope.as_ref().unwrap().context_id
    );
    assert_eq!(ptc.ptc_sampling.as_ref().unwrap().slot_positions, [6, 10, 19, 26]);
    let all = all.ptc_sampling.as_ref().unwrap();
    assert_eq!(all.slots_per_epoch.unwrap().value, 32);
    assert!(all.slot_positions.iter().copied().eq(0..32));
    assert_eq!(
        snapshot.envelope.as_ref().unwrap().context_id,
        explicit.envelope.as_ref().unwrap().context_id
    );
    assert_eq!(
        explicit.attestation_sampling.as_ref().unwrap().slot_positions,
        [4, 8, 16, 24]
    );
    assert!(explicit.attestation_rotating_sampling.is_none());
    assert_eq!(
        explicit.attestation_subscriptions.as_ref().unwrap().status,
        "available"
    );
    assert!(undeclared.ptc_sampling.is_none());
    assert_eq!(undeclared.instrumentation_revision, "ptc-fixture-v1");
    assert!(rotating.attestation_sampling.is_none());
    let legacy = rotating.attestation_rotating_sampling.as_ref().unwrap();
    assert_eq!(legacy.slots_per_epoch.unwrap().value, 32);
    assert_eq!(legacy.slots_sampled.unwrap().value, 4);
    assert_eq!(legacy.seed, format!("0x{}", "42".repeat(32)));
}

#[tokio::test]
async fn vote_profiles_reject_malformed_fields_per_record() {
    let h = Harness::start().await;
    let (ptc, attestation, legacy) = vote_fixtures();
    let cases = [
        (&ptc[0], "/data/ptc_sampling/slots_per_epoch", json!(0)),
        (&ptc[0], "/data/ptc_sampling/slots_per_epoch", json!(65)),
        (&ptc[0], "/data/ptc_sampling/slot_positions", json!([])),
        (&ptc[0], "/data/ptc_sampling/slot_positions", json!([0, 0])),
        (&ptc[0], "/data/ptc_sampling/slot_positions", json!([3, 2])),
        (&ptc[0], "/data/ptc_sampling/slot_positions", json!([0, 32])),
        (&ptc[0], "/data/ptc_sampling/slot_positions", json!([0, -1])),
        (&ptc[0], "/data/ptc_sampling/slot_positions", json!([0, 1.0])),
        (&ptc[0], "/data/ptc_sampling/slot_positions", json!([0, "1"])),
        (&ptc[0], "/data/ptc_sampling", Json::Null),
        (&ptc[1], "/data/gossip_id_rule", json!("not_applicable")),
        (&ptc[4], "/data/source", json!("api")),
        (
            &ptc[4],
            "/data/object/fork_digest",
            json!({"missing": "not_exposed"}),
        ),
        (&ptc[4], "/data/object/payload_present", json!(0)),
        (&attestation[0], "/data/attestation_sampling", Json::Null),
        (&attestation[4], "/data/attestation_subnet", json!(64)),
        (&attestation[6], "/data/subnets", json!([0, 0])),
        (&attestation[8], "/data/subnets", json!([])),
        (
            &legacy[1],
            "/data/attestation_sampling/slots_per_epoch",
            json!(31),
        ),
        (&legacy[1], "/data/attestation_sampling/seed", json!("0x42")),
        (&ptc[0], "/schema_version", json!("eth.telemetry/0.5")),
    ];
    let mut request = logs_request(&ptc[4]);
    for (source, path, value) in &cases {
        let mut record = (*source).clone();
        *record.pointer_mut(path).unwrap() = value.clone();
        append_log(&mut request, &record);
    }
    let mut mixed = legacy[1].clone();
    mixed["data"]["attestation_sampling"]["slot_positions"] = json!([4]);
    append_log(&mut request, &mixed);
    let mut unrelated = attestation[0].clone();
    unrelated["data"]["ptc_sampling"] = ptc[0]["data"]["ptc_sampling"].clone();
    append_log(&mut request, &unrelated);
    let response = h.logs().await.export(request).await.unwrap().into_inner();
    assert_eq!(
        response.partial_success.unwrap().rejected_log_records,
        cases.len() as i64 + 2
    );
    assert_eq!(h.take_events().len(), 1);
}
