#![cfg(all(feature = "heap-profiling", feature = "cannon"))]

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Child, Command, Stdio},
};

struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_heap_profiling_build_serves_a_jemalloc_heap_profile() {
    let [port] = xatu_testutil::free_ports().unwrap();
    let pprof = format!("127.0.0.1:{port}");
    let config = std::env::temp_dir().join(format!("xatu-heap-profile-{}.yaml", std::process::id()));
    std::fs::write(
        &config,
        format!(
            "name: heap\npprofAddr: {pprof}\nmetricsAddr: \"\"\nethereum:\n  beacon:\n    address: http://127.0.0.1:1\ncoordinator:\n  address: 127.0.0.1:1\noutputs:\n  - name: stdout\n    type: stdout\n"
        ),
    )
    .unwrap();
    let mut cannon = Killed(
        Command::new(env!("CARGO_BIN_EXE_xatu"))
            .args(["cannon", "--config"])
            .arg(&config)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let logs = BufReader::new(cannon.0.stderr.take().unwrap());
    let started = logs
        .lines()
        .map_while(Result::ok)
        .any(|line| line.contains("Starting Xatu in cannon mode"));
    assert!(started, "cannon exited before starting");

    let mut http = TcpStream::connect(pprof).unwrap();
    http.write_all(b"GET /debug/pprof/heap HTTP/1.0\r\n\r\n").unwrap();
    let mut response = Vec::new();
    http.read_to_end(&mut response).unwrap();
    let split = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let (head, body) = (
        String::from_utf8_lossy(&response[..split]),
        &response[split + 4..],
    );

    assert!(
        head.lines().next().is_some_and(|status| status.contains(" 200 ")),
        "{head}\n\n{}",
        String::from_utf8_lossy(body)
    );
    assert_eq!(body[..2], [0x1f, 0x8b], "the profile is gzipped");
}
