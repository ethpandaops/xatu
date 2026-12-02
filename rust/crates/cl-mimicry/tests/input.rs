use std::time::Duration;

use tokio::{io::AsyncWriteExt, net::TcpStream, sync::watch};
use xatu_cl_mimicry::input::{InputConfig, start};

#[tokio::test]
async fn stopping_the_input_closes_the_queue_after_the_lines_already_read() {
    let address = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .to_string();
    let cfg = InputConfig {
        input_type: "tcp".into(),
        address: address.clone(),
        ..InputConfig::default()
    };
    let (stop, stopped) = watch::channel(false);
    let (lines, _handle) = start(&cfg, stopped).await.unwrap();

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
