use std::io::Write as _;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use flate2::{Compression, write::GzEncoder};
use futures::{StreamExt as _, TryStreamExt as _};
use object_store::{
    Attribute, Attributes, ObjectStore as _, PutOptions,
    aws::{AmazonS3, AmazonS3Builder},
    list::{PaginatedListOptions, PaginatedListStore as _},
    path::Path,
};
use serde::{Deserialize, Serialize};
use xatu_proto::xatu::{client_meta::AdditionalData, decorated_event::Data, event::Name};

use super::{Event, Sink};
use crate::{
    filter::{EventFilter, EventFilterConfig},
    processor::ShippingMethod,
};

pub const SINK_TYPE: &str = "s3blobstore";

const CONTENT_TYPE: &str = "text/plain";
const CONTENT_ENCODING: &str = "gzip";

/// The `s3blobstore` sink config: the S3 client settings plus the object key
/// layout `<keyPrefix><network>/<versioned_hash><keySuffix>` and upload concurrency.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub insecure: bool,
    pub key_prefix: String,
    pub key_suffix: String,
    pub concurrency: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            bucket: String::new(),
            region: "auto".into(),
            access_key_id: String::new(),
            secret_access_key: String::new(),
            insecure: false,
            key_prefix: String::new(),
            key_suffix: ".gz".into(),
            concurrency: 8,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.endpoint.is_empty() {
            bail!("endpoint is required");
        }
        if self.bucket.is_empty() {
            bail!("bucket is required");
        }
        if self.access_key_id.is_empty() {
            bail!("accessKeyId is required");
        }
        if self.secret_access_key.is_empty() {
            bail!("secretAccessKey is required");
        }
        if self.concurrency <= 0 {
            bail!("concurrency must be > 0");
        }
        Ok(())
    }
}

/// Archives `BEACON_API_ETH_V1_BEACON_BLOB_SIDECAR` blobs to an S3-compatible
/// store, gzip-compressed, one object per blob. Uploads are inline, so a caller's
/// checkpoint only advances once the store accepted every blob of the batch.
pub struct S3BlobStoreSink {
    name: String,
    store: AmazonS3,
    bucket: String,
    filter: EventFilter,
    key_prefix: String,
    key_suffix: String,
    concurrency: usize,
}

pub fn new(
    name: &str,
    config: &Config,
    filter: &EventFilterConfig,
    shipping: ShippingMethod,
) -> Result<S3BlobStoreSink> {
    config.validate()?;
    if shipping != ShippingMethod::Sync {
        tracing::warn!(
            output_name = name,
            output_type = SINK_TYPE,
            shipping_method = ?shipping,
            "s3blobstore ignores shippingMethod; uploads are inline"
        );
    }
    let endpoint = if config.endpoint.contains("://") {
        config.endpoint.clone()
    } else {
        let scheme = if config.insecure { "http" } else { "https" };
        format!("{scheme}://{}", config.endpoint)
    };
    let store = AmazonS3Builder::new()
        .with_allow_http(config.insecure || endpoint.starts_with("http://"))
        .with_endpoint(endpoint)
        .with_bucket_name(&config.bucket)
        .with_region(&config.region)
        .with_access_key_id(&config.access_key_id)
        .with_secret_access_key(&config.secret_access_key)
        .with_virtual_hosted_style_request(false)
        .build()
        .map_err(|e| anyhow!("creating s3 client: constructing s3 client: {e}"))?;
    Ok(S3BlobStoreSink {
        name: name.to_string(),
        store,
        bucket: config.bucket.clone(),
        filter: EventFilter::new(filter)?,
        key_prefix: config.key_prefix.clone(),
        key_suffix: config.key_suffix.clone(),
        concurrency: usize::try_from(config.concurrency).unwrap_or(1),
    })
}

fn gzip(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

impl S3BlobStoreSink {
    async fn upload(&self, event: &Event) -> Result<()> {
        let client = event.meta.as_ref().and_then(|m| m.client.as_ref());
        let network = client
            .and_then(|c| c.ethereum.as_ref())
            .and_then(|e| e.network.as_ref())
            .map_or("", |n| n.name.as_str());
        let versioned_hash = match client.and_then(|c| c.additional_data.as_ref()) {
            Some(AdditionalData::EthV1BeaconBlobSidecar(d)) => d.versioned_hash.as_str(),
            _ => "",
        };
        let blob = match &event.data {
            Some(Data::EthV1BeaconBlockBlobSidecar(s)) => s.blob.as_str(),
            _ => "",
        };
        if network.is_empty() || versioned_hash.is_empty() || blob.is_empty() {
            bail!(
                "blob_sidecar event {} missing required fields (network={} versioned_hash={} blob={})",
                event.event.as_ref().map_or("", |e| e.id.as_str()),
                !network.is_empty(),
                !versioned_hash.is_empty(),
                !blob.is_empty()
            );
        }
        let blob = blob.to_owned();
        let body = tokio::task::spawn_blocking(move || gzip(blob.as_bytes()))
            .await?
            .map_err(|e| anyhow!("gzipping blob {versioned_hash}: {e}"))?;
        let key = format!("{}{network}/{versioned_hash}{}", self.key_prefix, self.key_suffix);
        let attributes = Attributes::from_iter([
            (Attribute::ContentType, CONTENT_TYPE),
            (Attribute::ContentEncoding, CONTENT_ENCODING),
        ]);
        self.store
            .put_opts(
                &Path::from(key.as_str()),
                body.into(),
                PutOptions {
                    attributes,
                    ..PutOptions::default()
                },
            )
            .await
            .map_err(|e| {
                anyhow!(
                    "uploading blob {key}: putting object {key:?} to bucket {:?}: {e}",
                    self.bucket
                )
            })?;
        Ok(())
    }
}

#[async_trait]
impl Sink for S3BlobStoreSink {
    async fn start(&self) -> Result<()> {
        let opts = PaginatedListOptions {
            max_keys: Some(1),
            ..PaginatedListOptions::default()
        };
        match self.store.list_paginated(None, opts).await {
            Ok(_) => Ok(()),
            Err(e) if e.to_string().contains("NoSuchBucket") => {
                bail!("bucket {:?} does not exist or is not accessible", self.bucket)
            }
            Err(e) => bail!("checking bucket {:?}: {e}", self.bucket),
        }
    }

    async fn stop(&self) -> Result<()> {
        Ok(())
    }

    fn sink_type(&self) -> &str {
        SINK_TYPE
    }

    fn name(&self) -> &str {
        &self.name
    }

    async fn handle_new_decorated_events(&self, events: Vec<Event>) -> Result<()> {
        let mut blobs = Vec::with_capacity(events.len());
        for event in events {
            let is_blob = event
                .event
                .as_ref()
                .is_some_and(|e| e.name == Name::BeaconApiEthV1BeaconBlobSidecar as i32);
            if !is_blob {
                continue;
            }
            if self
                .filter
                .should_be_dropped(&event)
                .map_err(|e| anyhow!("filtering event: {e}"))?
            {
                continue;
            }
            blobs.push(event);
        }
        futures::stream::iter(blobs)
            .map(|event| async move { self.upload(&event).await })
            .buffer_unordered(self.concurrency)
            .try_collect::<()>()
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(yaml: &str) -> Config {
        super::super::decode(&Some(serde_yaml::from_str(yaml).unwrap())).unwrap()
    }

    #[test]
    fn defaults_and_validation() {
        let cfg = decode("endpoint: e\nbucket: b\naccessKeyId: k\nsecretAccessKey: s");
        assert_eq!(cfg.region, "auto");
        assert_eq!(cfg.key_suffix, ".gz");
        assert_eq!(cfg.key_prefix, "");
        assert_eq!(cfg.concurrency, 8);
        assert!(!cfg.insecure);
        cfg.validate().unwrap();
        for (yaml, err) in [
            (
                "bucket: b\naccessKeyId: k\nsecretAccessKey: s",
                "endpoint is required",
            ),
            (
                "endpoint: e\naccessKeyId: k\nsecretAccessKey: s",
                "bucket is required",
            ),
            (
                "endpoint: e\nbucket: b\nsecretAccessKey: s",
                "accessKeyId is required",
            ),
            (
                "endpoint: e\nbucket: b\naccessKeyId: k",
                "secretAccessKey is required",
            ),
            (
                "endpoint: e\nbucket: b\naccessKeyId: k\nsecretAccessKey: s\nconcurrency: 0",
                "concurrency must be > 0",
            ),
        ] {
            assert_eq!(decode(yaml).validate().unwrap_err().to_string(), err);
        }
    }
}
