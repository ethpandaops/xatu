use std::{future::IntoFuture as _, io::Read as _, sync::Arc};

use object_store::{Attribute, ObjectStoreExt as _, aws::AmazonS3Builder, path::Path};
use xatu_common::{output, processor::ShippingMethod};
use xatu_proto::xatu::{
    ClientMeta, DecoratedEvent, Event, Meta,
    client_meta::{self, AdditionalData, AdditionalEthV1BeaconBlobSidecarData},
    decorated_event::Data,
    eth::v1::BlobSidecar,
    event::Name,
};

const ACCESS_KEY: &str = "minioadmin";
const SECRET_KEY: &str = "minioadmin";

fn endpoint() -> String {
    std::env::var("XATU_S3_TEST_ENDPOINT").unwrap_or_else(|_| "127.0.0.1:19900".into())
}

fn sink(bucket: &str, extra: &str) -> anyhow::Result<Arc<dyn output::Sink>> {
    let yaml = format!(
        "name: blobs\ntype: s3blobstore\nconfig:\n  endpoint: {}\n  bucket: {bucket}\n  region: us-east-1\n  accessKeyId: {ACCESS_KEY}\n  secretAccessKey: {SECRET_KEY}\n  insecure: true\n{extra}",
        endpoint()
    );
    let cfg: output::Config = serde_yaml::from_str(&yaml)?;
    output::new_sink(&cfg, ShippingMethod::Sync)
}

fn event(name: Name, id: &str, network: &str, hash: &str, blob: &str) -> output::Event {
    Arc::new(DecoratedEvent {
        event: Some(Event {
            name: name as i32,
            id: id.into(),
            ..Default::default()
        }),
        meta: Some(Meta {
            client: Some(ClientMeta {
                ethereum: Some(client_meta::Ethereum {
                    network: Some(client_meta::ethereum::Network {
                        name: network.into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                additional_data: Some(AdditionalData::EthV1BeaconBlobSidecar(
                    AdditionalEthV1BeaconBlobSidecarData {
                        versioned_hash: hash.into(),
                        ..Default::default()
                    },
                )),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: Some(Data::EthV1BeaconBlockBlobSidecar(BlobSidecar {
            blob: blob.into(),
            ..Default::default()
        })),
    })
}

#[tokio::test]
#[ignore = "needs MinIO at XATU_S3_TEST_ENDPOINT (default 127.0.0.1:19900, minioadmin credentials) with bucket xatu-test"]
async fn uploads_gzipped_blobs_under_the_key_layout() {
    let sink = sink("xatu-test", "  keyPrefix: archive/\n  concurrency: 2\n").unwrap();
    sink.start().await.unwrap();
    let blobs: Vec<(String, String)> = (0..5)
        .map(|i| (format!("0x01{i:062x}"), format!("0x{}", "ab".repeat(1000 + i))))
        .collect();
    let mut events: Vec<output::Event> = blobs
        .iter()
        .map(|(hash, blob)| event(Name::BeaconApiEthV1BeaconBlobSidecar, "id", "testnet", hash, blob))
        .collect();
    events.push(event(
        Name::BeaconApiEthV2BeaconBlock,
        "other",
        "testnet",
        "0xother",
        "0xother",
    ));
    sink.handle_new_decorated_events(events).await.unwrap();

    let store = AmazonS3Builder::new()
        .with_endpoint(format!("http://{}", endpoint()))
        .with_bucket_name("xatu-test")
        .with_region("us-east-1")
        .with_access_key_id(ACCESS_KEY)
        .with_secret_access_key(SECRET_KEY)
        .with_allow_http(true)
        .build()
        .unwrap();
    for (hash, blob) in &blobs {
        let got = store
            .get(&Path::from(format!("archive/testnet/{hash}.gz")))
            .await
            .unwrap();
        assert_eq!(
            got.attributes.get(&Attribute::ContentEncoding).map(AsRef::as_ref),
            Some("gzip")
        );
        assert_eq!(
            got.attributes.get(&Attribute::ContentType).map(AsRef::as_ref),
            Some("text/plain")
        );
        let body = got.bytes().await.unwrap();
        let mut decoded = String::new();
        flate2::read::GzDecoder::new(&body[..])
            .read_to_string(&mut decoded)
            .unwrap();
        assert_eq!(&decoded, blob);
    }
    assert!(
        store
            .head(&Path::from("archive/testnet/0xother.gz"))
            .await
            .is_err()
    );

    let err = sink
        .handle_new_decorated_events(vec![event(
            Name::BeaconApiEthV1BeaconBlobSidecar,
            "missing",
            "",
            "0x01",
            "0xab",
        )])
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "blob_sidecar event missing missing required fields (network=false versioned_hash=true blob=true)"
    );
}

#[tokio::test]
#[ignore = "needs MinIO at XATU_S3_TEST_ENDPOINT (default 127.0.0.1:19900, minioadmin credentials)"]
async fn start_fails_for_a_missing_bucket() {
    let err = sink("does-not-exist", "").unwrap().start().await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "bucket \"does-not-exist\" does not exist or is not accessible"
    );
}

#[tokio::test]
async fn an_endpoint_with_a_scheme_is_used_as_written() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let no_such_bucket = axum::Router::new().fallback(|| async {
        (
            axum::http::StatusCode::NOT_FOUND,
            "<Error><Code>NoSuchBucket</Code><Message>The specified bucket does not exist</Message></Error>",
        )
    });
    tokio::spawn(axum::serve(listener, no_such_bucket).into_future());
    let yaml = format!(
        "name: blobs\ntype: s3blobstore\nconfig:\n  endpoint: http://{addr}\n  bucket: missing\n  region: us-east-1\n  accessKeyId: {ACCESS_KEY}\n  secretAccessKey: {SECRET_KEY}\n"
    );
    let cfg: output::Config = serde_yaml::from_str(&yaml).unwrap();
    let err = output::new_sink(&cfg, ShippingMethod::Sync)
        .unwrap()
        .start()
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "bucket \"missing\" does not exist or is not accessible"
    );
}
