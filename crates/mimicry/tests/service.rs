use std::{net::TcpListener, time::Duration};

use tokio::{
    signal::unix::{SignalKind, signal},
    sync::oneshot,
};
use tokio_util::sync::CancellationToken;

fn config(extra: &str) -> serde_yaml::Value {
    let yaml = format!(
        "{extra}\nntpServer: 127.0.0.1:1\ncoordinator: {{type: static, config: {{nodeRecords: ['enode://dd47aff4da11c82496fec9253a1d2dac8c4abdbf93ff7458cf7965447355c265907b41dbd8c4b1dded6ae28b5a4d2d6b4d3fdad2950e5b6ef56169958b80b450@127.0.0.1:1']}}}}\noutputs: [{{name: stdout, type: stdout}}]"
    );
    serde_yaml::from_str(&yaml).unwrap_or_default()
}

#[tokio::test]
async fn a_probe_address_in_use_fails_the_service_instead_of_exiting_the_process() {
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = taken.local_addr().unwrap();

    let service = xatu_mimicry::service(
        "mimicry",
        config(&format!("probeAddr: '{addr}'")),
        CancellationToken::new(),
        oneshot::channel().0,
    )
    .unwrap();

    assert_eq!(
        service.await.unwrap_err().to_string(),
        format!("listen tcp {addr}: bind: address already in use")
    );
}

#[tokio::test(start_paused = true)]
async fn a_service_ignores_sigterm_and_stops_when_its_shutdown_is_cancelled() {
    let mut sigterm = signal(SignalKind::terminate()).unwrap();
    let shutdown = CancellationToken::new();
    let (ready, started) = oneshot::channel();
    let service = xatu_mimicry::service("mimicry", config(""), shutdown.clone(), ready).unwrap();
    let mut service = tokio::spawn(service);
    started.await.unwrap();

    let killed = std::process::Command::new("kill")
        .args(["-TERM", &std::process::id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    sigterm.recv().await;

    assert!(
        tokio::time::timeout(Duration::from_secs(60), &mut service)
            .await
            .is_err(),
        "the service stopped on SIGTERM"
    );
    shutdown.cancel();
    service.await.unwrap().unwrap();
}
