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
    ClientMeta, DecoratedEvent, decorated_event::Data as EventData, event::Name, telemetry::metrics::sum,
};
use xatu_sentry::otlp::{Admission, Config, Receiver};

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
        let outputs = Arc::new(Mutex::new(Outputs::default()));
        let (meta, emit) = (outputs.clone(), outputs.clone());
        let receiver = Receiver::new(
            Config {
                enabled: true,
                grpc_addr: "127.0.0.1:0".into(),
                http_addr: "127.0.0.1:0".into(),
                metric_name_prefixes: prefixes.iter().map(|prefix| (*prefix).into()).collect(),
            },
            Arc::new(move || match &meta.lock().unwrap().meta_error {
                Some(e) => Err(anyhow::anyhow!("{e}")),
                None => Ok(ClientMeta {
                    name: "test-sentry".into(),
                    ..Default::default()
                }),
            }),
            Arc::new(move |event, _| {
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
        _ => None,
    }
}

fn log_record(record: &Json) -> LogRecord {
    let name = record["event_name"].as_str().unwrap();
    let prefix = match name {
        "eth.cl.traffic_context" => "eth.cl.traffic.",
        n if n.starts_with("eth.cl.") => "eth.cl.",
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
        "pq.aggregate_receive_incomplete" => &["eth.telemetry/0.6"],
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
    assert_eq!((accepted, rejected), (839, 204));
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

    h.outputs.lock().unwrap().admissions.clear();
    h.outputs.lock().unwrap().meta_error = Some("genesis is not available".into());
    let status = h.logs().await.export(two.clone()).await.unwrap_err();
    assert_eq!(status.code(), tonic::Code::Unavailable);
    assert_eq!(
        status.message(),
        "client metadata is not available yet: genesis is not available"
    );
    let (code, body) = h
        .post("/v1/logs", "application/x-protobuf", None, two.encode_to_vec())
        .await;
    assert_eq!(code, 503);
    let status = RpcStatus::decode(body.as_slice()).unwrap();
    assert_eq!(status.code, tonic::Code::Unavailable as i32);
    assert_eq!(
        status.message,
        "client metadata is not available yet: genesis is not available"
    );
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
