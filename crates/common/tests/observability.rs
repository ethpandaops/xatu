use std::{
    future::IntoFuture as _,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{Arc, mpsc},
    time::Duration,
};

use anyhow::Result;
use axum::{Router, body::Body, http::HeaderMap};
use http_body_util::BodyExt as _;
use opentelemetry::{
    Context,
    context::FutureExt as _,
    trace::{Span as _, TraceContextExt as _, Tracer as _},
};
use opentelemetry_proto::tonic::{
    collector::trace::v1::ExportTraceServiceRequest,
    common::v1::any_value::Value,
    trace::v1::{Span, status::StatusCode},
};
use prost::Message as _;
use tower::ServiceExt as _;
use xatu_common::{
    filter::EventFilterConfig,
    observability::{self, SamplingConfig, TracingConfig},
    output::{Sink as _, http},
    processor::ShippingMethod,
};
use xatu_proto::xatu::DecoratedEvent;

static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

type Request = (String, Vec<u8>);

fn serve(listener: &TcpListener, requests: &mpsc::Sender<Request>) -> Result<()> {
    for stream in listener.incoming() {
        let mut stream = stream?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut request_line = String::new();
        reader.read_line(&mut request_line)?;
        let mut content_length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line)?;
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                content_length = value.trim().parse()?;
            }
        }
        let mut body = vec![0; content_length];
        reader.read_exact(&mut body)?;
        requests.send((request_line.trim_end().to_string(), body))?;
        stream.write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: application/x-protobuf\r\ncontent-length: 0\r\n\r\n",
        )?;
    }
    Ok(())
}

fn collector() -> Result<(TracingConfig, mpsc::Receiver<Request>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = listener.local_addr()?.to_string();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || serve(&listener, &tx));
    let config = TracingConfig {
        enabled: true,
        endpoint,
        insecure: true,
        compression: false,
        sampling: SamplingConfig { rate: 1.0 },
        ..TracingConfig::default()
    };
    Ok((config, rx))
}

fn exported_spans(requests: &mpsc::Receiver<Request>) -> Result<Vec<Span>> {
    let mut bodies = vec![requests.recv_timeout(Duration::from_secs(10))?.1];
    bodies.extend(requests.try_iter().map(|(_, body)| body));
    let mut spans = Vec::new();
    for body in bodies {
        for resource in ExportTraceServiceRequest::decode(body.as_slice())?.resource_spans {
            spans.extend(resource.scope_spans.into_iter().flat_map(|s| s.spans));
        }
    }
    Ok(spans)
}

fn span<'a>(spans: &'a [Span], name: &str) -> &'a Span {
    spans
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| unreachable!("no {name} span in {spans:?}"))
}

fn attribute<'a>(span: &'a Span, key: &str) -> Option<&'a str> {
    span.attributes
        .iter()
        .find(|kv| kv.key == key)
        .and_then(|kv| kv.value.as_ref()?.value.as_ref())
        .map(|v| match v {
            Value::StringValue(s) => s.as_str(),
            _ => "<not a string>",
        })
}

#[test]
fn spans_export_until_the_last_guard_drops_and_again_after_a_new_setup() {
    let _serial = SERIAL.blocking_lock();
    let (config, requests) = collector().unwrap();

    let first = observability::setup(&config, "xatu-server", "test").unwrap();
    let second = observability::setup(&config, "xatu-sentry", "test").unwrap();
    drop(first);
    assert!(observability::enabled());

    let mut span = observability::tracer().start("after the first guard dropped");
    assert!(span.is_recording());
    span.end();
    drop(second);

    assert!(!observability::enabled());
    assert_eq!(
        requests.recv_timeout(Duration::from_secs(10)).unwrap().0,
        "POST /v1/traces HTTP/1.1"
    );

    let restarted = observability::setup(&config, "xatu-server", "test").unwrap();
    observability::tracer().start("after a restart").end();
    drop(restarted);
    assert_eq!(
        requests.recv_timeout(Duration::from_secs(10)).unwrap().0,
        "POST /v1/traces HTTP/1.1"
    );
}

async fn http_sink_to_local_server() -> Result<(http::Config, String)> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(axum::serve(listener, Router::new().fallback(|| async { "" })).into_future());
    let config = http::Config {
        address: format!("http://USERSECRET:PASSSECRET@{addr}/PATHSECRET?key=QUERYSECRET"),
        ..http::Config::default()
    };
    Ok((config, format!("http://{addr}")))
}

async fn send_one_event(config: http::Config, name: &str) -> Result<()> {
    let sink = http::new(name, config, &EventFilterConfig::default(), ShippingMethod::Sync)?;
    sink.start().await?;
    sink.handle_new_decorated_events(vec![Arc::new(DecoratedEvent::default())])
        .await?;
    sink.stop().await
}

#[tokio::test(flavor = "multi_thread")]
async fn http_client_spans_name_only_the_endpoint_origin() {
    let _serial = SERIAL.lock().await;
    let (tracing, requests) = collector().unwrap();
    let (config, origin) = http_sink_to_local_server().await.unwrap();
    let guard = observability::setup(&tracing, "xatu-sentry", "test").unwrap();
    send_one_event(config, "url-full").await.unwrap();
    drop(guard);

    let spans = exported_spans(&requests).unwrap();
    assert_eq!(
        attribute(span(&spans, "HTTP POST"), "url.full"),
        Some(origin.as_str())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn http_client_spans_are_children_that_leave_the_caller_span_alone() {
    let _serial = SERIAL.lock().await;
    let (tracing, requests) = collector().unwrap();
    let (config, _) = http_sink_to_local_server().await.unwrap();
    let guard = observability::setup(&tracing, "xatu-sentry", "test").unwrap();
    let parent = Context::current_with_span(observability::tracer().start("caller"));
    send_one_event(config, "client-span-parent")
        .with_context(parent.clone())
        .await
        .unwrap();
    parent.span().end();
    drop(guard);

    let spans = exported_spans(&requests).unwrap();
    let caller = span(&spans, "caller");
    let client = span(&spans, "HTTP POST");
    assert_eq!(client.parent_span_id, caller.span_id);
}

#[tokio::test(flavor = "multi_thread")]
async fn grpc_server_spans_end_with_the_status_from_the_trailers() {
    let _serial = SERIAL.lock().await;
    let (tracing, requests) = collector().unwrap();
    let guard = observability::setup(&tracing, "xatu-server", "test").unwrap();
    let app = Router::new()
        .route(
            "/xatu.EventIngester/CreateEvents",
            axum::routing::post(|| async {
                let mut trailers = HeaderMap::new();
                trailers.insert("grpc-status", "14".parse().unwrap());
                trailers.insert("grpc-message", "overloaded".parse().unwrap());
                axum::response::Response::builder()
                    .header("content-type", "application/grpc")
                    .body(Body::new(
                        Body::from(vec![0u8; 5]).with_trailers(async move { Some(Ok(trailers)) }),
                    ))
                    .unwrap()
            }),
        )
        .layer(axum::middleware::from_fn(observability::grpc_server));
    let res = app
        .oneshot(
            axum::http::Request::post("/xatu.EventIngester/CreateEvents")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let trailers = res.into_body().collect().await.unwrap().trailers().cloned();
    assert_eq!(trailers.unwrap()["grpc-status"], "14");
    drop(guard);

    let spans = exported_spans(&requests).unwrap();
    let server = span(&spans, "xatu.EventIngester/CreateEvents");
    assert_eq!(attribute(server, "rpc.response.status_code"), Some("UNAVAILABLE"));
    assert_eq!(
        server.status.as_ref().map(|s| (s.code, s.message.as_str())),
        Some((StatusCode::Error as i32, "overloaded"))
    );
}
