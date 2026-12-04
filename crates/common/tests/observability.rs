use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::mpsc,
    time::Duration,
};

use anyhow::Result;
use opentelemetry::trace::{Span, Tracer};
use xatu_common::observability::{self, SamplingConfig, TracingConfig};

fn serve(listener: &TcpListener, requests: &mpsc::Sender<String>) -> Result<()> {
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
        stream.write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: application/x-protobuf\r\ncontent-length: 0\r\n\r\n",
        )?;
        requests.send(request_line.trim_end().to_string())?;
    }
    Ok(())
}

fn collector() -> Result<(String, mpsc::Receiver<String>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = listener.local_addr()?.to_string();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || serve(&listener, &tx));
    Ok((endpoint, rx))
}

#[test]
fn spans_export_until_the_last_guard_drops_and_again_after_a_new_setup() {
    let (endpoint, requests) = collector().unwrap();
    let config = TracingConfig {
        enabled: true,
        endpoint,
        insecure: true,
        compression: false,
        sampling: SamplingConfig { rate: 1.0 },
        ..TracingConfig::default()
    };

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
        requests.recv_timeout(Duration::from_secs(10)).unwrap(),
        "POST /v1/traces HTTP/1.1"
    );

    let restarted = observability::setup(&config, "xatu-server", "test").unwrap();
    observability::tracer().start("after a restart").end();
    drop(restarted);
    assert_eq!(
        requests.recv_timeout(Duration::from_secs(10)).unwrap(),
        "POST /v1/traces HTTP/1.1"
    );
}
