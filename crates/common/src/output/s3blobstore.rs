use std::io::Read as _;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use futures::{StreamExt as _, TryStreamExt as _};
use object_store::{
    Attribute, Attributes, ObjectStore as _, ObjectStoreExt as _, PutMode, PutOptions, PutPayload,
    aws::{AmazonS3, AmazonS3Builder},
    list::{PaginatedListOptions, PaginatedListStore as _},
    path::Path,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use xatu_proto::xatu::{client_meta::AdditionalData, decorated_event::Data, event::Name};

use super::{Event, Sink};
use crate::{
    filter::{EventFilter, EventFilterConfig},
    processor::ShippingMethod,
};

pub const SINK_TYPE: &str = "s3blobstore";

const CONTENT_TYPE: &str = "text/plain";
const CONTENT_ENCODING: &str = "gzip";

const STORED: &str = "stored";
const ALREADY_STORED: &str = "already_stored";
const DIFFERENT_CONTENT: &str = "different_content";
const UNREADABLE: &str = "unreadable";

static BLOBS: std::sync::LazyLock<prometheus::CounterVec> = std::sync::LazyLock::new(|| {
    crate::metrics::counter_vec(
        "xatu_s3blobstore_blobs_total",
        "Blobs handled, by output, network and result (stored, already_stored: the same blob was \
         there, different_content: another blob was there and both are kept, unreadable: an object \
         that does not decode was there and both are kept)",
        &["output", "network", "result"],
    )
});

/// The `s3blobstore` sink config: the S3 client settings plus the object key
/// layout `<keyPrefix><network>/<versioned_hash><keySuffix>` and upload concurrency.
/// A stored object is never replaced. A blob whose content differs from the one stored
/// under its versioned hash goes to `<versioned_hash>.<sha256 of the blob><keySuffix>`,
/// and so does one whose stored object does not decode.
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
        let (blob, body) = tokio::task::spawn_blocking(crate::logging::in_task_context_blocking(move || {
            super::http::gzip(blob.as_bytes()).map(|body| (blob, body))
        }))
        .await?
        .map_err(|e| anyhow!("gzipping blob {versioned_hash}: {e}"))?;
        let body = PutPayload::from(body);
        let object = format!("{}{network}/{versioned_hash}", self.key_prefix);
        let key = format!("{object}{}", self.key_suffix);
        if self.create(&key, body.clone()).await? {
            self.count(network, STORED);
            return Ok(());
        }
        let result = match self.stored_blob(&key).await? {
            Some(stored) if stored == blob => {
                self.count(network, ALREADY_STORED);
                return Ok(());
            }
            Some(_) => DIFFERENT_CONTENT,
            None => UNREADABLE,
        };
        let content = hex::decode(blob.trim_start_matches("0x"))
            .map_err(|e| anyhow!("decoding blob {versioned_hash}: {e}"))?;
        let conflict_key = format!(
            "{object}.{}{}",
            hex::encode(Sha256::digest(&content)),
            self.key_suffix
        );
        self.create(&conflict_key, body).await?;
        self.count(network, result);
        let message = if result == UNREADABLE {
            "Stored blob does not decode; it is kept and the new one is stored next to it"
        } else {
            "Blob differs from the one stored under its versioned hash; both are kept"
        };
        tracing::error!(
            output_name = self.name,
            output_type = SINK_TYPE,
            network,
            versioned_hash,
            key,
            conflict_key,
            "{message}"
        );
        Ok(())
    }

    /// Whether the object was written; false when one already exists under the key.
    async fn create(&self, key: &str, body: PutPayload) -> Result<bool> {
        let options = PutOptions {
            mode: PutMode::Create,
            attributes: Attributes::from_iter([
                (Attribute::ContentType, CONTENT_TYPE),
                (Attribute::ContentEncoding, CONTENT_ENCODING),
            ]),
            ..PutOptions::default()
        };
        match self.store.put_opts(&Path::from(key), body, options).await {
            Ok(_) => Ok(true),
            Err(object_store::Error::AlreadyExists { .. }) => Ok(false),
            Err(e) => bail!(
                "uploading blob {key}: putting object {key:?} to bucket {:?}: {e}",
                self.bucket
            ),
        }
    }

    /// The first line of the object, or `None` when it does not decode.
    async fn stored_blob(&self, key: &str) -> Result<Option<String>> {
        let read = async { self.store.get(&Path::from(key)).await?.bytes().await };
        let stored = read
            .await
            .map_err(|e| anyhow!("reading object {key:?} from bucket {:?}: {e}", self.bucket))?;
        tokio::task::spawn_blocking(move || {
            let mut text = String::new();
            flate2::read::MultiGzDecoder::new(&stored[..])
                .read_to_string(&mut text)
                .ok()
                .and_then(|_| text.lines().next().map(|line| line.trim().to_owned()))
        })
        .await
        .map_err(Into::into)
    }

    /// Exports every result of the network, so a zero `different_content` differs from no uploads.
    fn count(&self, network: &str, result: &str) {
        for known in [STORED, ALREADY_STORED, DIFFERENT_CONTENT, UNREADABLE] {
            BLOBS
                .with_label_values(&[self.name.as_str(), network, known])
                .inc_by(f64::from(u8::from(known == result)));
        }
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
