use std::time::Duration;

use tokio::{io::AsyncWriteExt, net::TcpStream, sync::watch};
use xatu_cl_mimicry::input::{InputConfig, Lines, MAX_LINE_BYTES, MAX_STREAMS, start};

async fn tcp_input() -> anyhow::Result<(String, Lines, watch::Sender<bool>)> {
    let address = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .to_string();
    let cfg = InputConfig {
        input_type: "tcp".into(),
        address: address.clone(),
        ..InputConfig::default()
    };
    let (stop, stopped) = watch::channel(false);
    let (lines, _handle) = start(&cfg, stopped).await?;
    Ok((address, lines, stop))
}

#[tokio::test(start_paused = true)]
async fn stopping_the_input_closes_the_queue_after_the_lines_already_read() {
    let (address, lines, stop) = tcp_input().await.unwrap();

    let mut stream = TcpStream::connect(&address).await.unwrap();
    stream.write_all(b"one\ntwo\n").await.unwrap();
    for expected in ["one", "two"] {
        let line = tokio::time::timeout(Duration::from_secs(5), lines.recv()).await;
        assert_eq!(line.unwrap().unwrap(), expected);
    }

    stop.send(true).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let _ = stream.write_all(b"after-stop\n").await;
    let next = tokio::time::timeout(Duration::from_secs(5), lines.recv()).await;
    assert!(
        next.unwrap().is_err(),
        "the queue should close instead of taking more lines"
    );
    assert!(TcpStream::connect(&address).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn lines_over_the_limit_are_skipped() {
    let (address, lines, _stop) = tcp_input().await.unwrap();

    let mut stream = TcpStream::connect(&address).await.unwrap();
    let mut long = vec![b'a'; MAX_LINE_BYTES + 1];
    long.push(b'\n');
    stream.write_all(&long).await.unwrap();
    stream.write_all(b"short\n").await.unwrap();

    let line = tokio::time::timeout(Duration::from_secs(5), lines.recv()).await;
    assert_eq!(line.unwrap().unwrap(), "short");
}

#[tokio::test(start_paused = true)]
async fn streams_over_the_limit_wait_for_one_to_close() {
    let (address, lines, _stop) = tcp_input().await.unwrap();

    let mut open = Vec::new();
    for _ in 0..MAX_STREAMS {
        let mut stream = TcpStream::connect(&address).await.unwrap();
        stream.write_all(b"open\n").await.unwrap();
        assert_eq!(lines.recv().await.unwrap(), "open");
        open.push(stream);
    }
    let mut waiting = TcpStream::connect(&address).await.unwrap();
    waiting.write_all(b"waiting\n").await.unwrap();
    let early = tokio::time::timeout(Duration::from_secs(5), lines.recv()).await;
    assert!(early.is_err(), "read {early:?} past the stream limit");

    drop(open.pop());
    let line = tokio::time::timeout(Duration::from_secs(5), lines.recv()).await;
    assert_eq!(line.unwrap().unwrap(), "waiting");
}
