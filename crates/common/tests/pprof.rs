use std::io::Read;

use anyhow::Result;
use pprof::protos::Message;
use tokio_util::task::AbortOnDropHandle;

async fn start() -> Result<(String, AbortOnDropHandle<()>)> {
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let addr = format!("127.0.0.1:{port}");
    let server = xatu_common::pprof::serve(&addr).await?;
    Ok((format!("http://{addr}"), server))
}

async fn get(url: &str) -> Result<(u16, String)> {
    let resp = reqwest::get(url).await?;
    let status = resp.status().as_u16();
    Ok((status, resp.text().await?))
}

#[tokio::test]
async fn serves_the_index_and_rejects_unknown_profiles() -> Result<()> {
    let (base, _server) = start().await?;
    let (status, body) = get(&format!("{base}/debug/pprof/")).await?;
    assert_eq!(status, 200);
    for name in ["cmdline", "heap", "profile"] {
        assert!(body.contains(&format!("<a href='{name}'>{name}</a>")), "{body}");
    }
    assert_eq!(get(&format!("{base}/debug/pprof/cmdline")).await?.0, 200);
    assert_eq!(
        get(&format!("{base}/metrics")).await?,
        (404, "404 page not found\n".into())
    );
    assert_eq!(
        get(&format!("{base}/debug/pprof/nope")).await?,
        (404, "Unknown profile\n".into())
    );
    let (status, body) = get(&format!("{base}/debug/pprof/goroutine")).await?;
    assert_eq!(status, 404);
    assert!(body.starts_with("Unknown profile: goroutine"), "{body}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn cpu_profile_is_gzipped_pprof() -> Result<()> {
    let (base, _server) = start().await?;
    let resp = reqwest::get(format!("{base}/debug/pprof/profile?seconds=1")).await?;
    assert_eq!(resp.status().as_u16(), 200);
    let gz = resp.bytes().await?;
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(gz.as_ref()).read_to_end(&mut raw)?;
    let profile = pprof::protos::Profile::parse_from_bytes(&raw)?;
    let types: Vec<&str> = profile
        .sample_type
        .iter()
        .map(|t| profile.string_table[t.ty as usize].as_str())
        .collect();
    assert_eq!(types, ["samples", "cpu"]);
    Ok(())
}

#[tokio::test]
async fn reports_bind_errors() -> Result<()> {
    let held = std::net::TcpListener::bind("127.0.0.1:0")?;
    let addr = held.local_addr()?.to_string();
    let err = xatu_common::pprof::serve(&addr)
        .await
        .expect_err("bind should fail");
    assert_eq!(
        err.to_string(),
        format!("listen tcp {addr}: bind: address already in use")
    );
    Ok(())
}

#[tokio::test]
async fn stops_serving_once_dropped_so_the_address_can_be_bound_again() -> Result<()> {
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let addr = format!("127.0.0.1:{port}");
    let server = xatu_common::pprof::serve(&addr).await?;
    drop(server);
    tokio::task::yield_now().await;
    let _again = xatu_common::pprof::serve(&addr).await?;
    Ok(())
}

#[tokio::test]
async fn rejects_a_cpu_profile_longer_than_an_hour() -> Result<()> {
    let (base, _server) = start().await?;
    let resp = reqwest::Client::new()
        .get(format!("{base}/debug/pprof/profile?seconds=3601"))
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await?;
    assert_eq!(resp.status().as_u16(), 400);
    assert_eq!(
        resp.text().await?,
        "profile duration of 3601s exceeds the limit of 3600s\n"
    );
    Ok(())
}
