use std::time::Duration;

use xatu_cl_mimicry::Args;

#[tokio::test(start_paused = true)]
async fn the_clock_drift_sync_stops_when_cl_mimicry_exits() {
    let ntp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let dir = std::env::temp_dir().join(format!("xatu-cl-mimicry-clock-drift-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("input.ndjson");
    std::fs::write(&input, "").unwrap();
    let config = dir.join("cl-mimicry.yaml");
    std::fs::write(
        &config,
        format!(
            "name: test\nmetricsAddr: \"\"\nntpServer: {}\nethereum:\n  network: mainnet\ninput:\n  type: file\n  path: {}\n  exitAtEof: true\n",
            ntp.local_addr().unwrap(),
            input.display()
        ),
    )
    .unwrap();

    xatu_cl_mimicry::run(
        Args {
            config,
            metrics_addr: None,
        },
        xatu_common::logging::Flags::default(),
    )
    .await
    .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    tokio::time::sleep(Duration::from_mins(15)).await;

    let mut requests = 0;
    while ntp.try_recv_from(&mut [0; 48]).is_ok() {
        requests += 1;
    }
    assert!(requests <= 1, "{requests} SNTP requests");
}
