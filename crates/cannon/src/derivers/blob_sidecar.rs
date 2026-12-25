use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, Result, anyhow, bail};
use eth2::{
    mixin::{RequestAccept, ResponseOptional},
    types::{Accept, BlockId},
};
use sha2::{Digest as _, Sha256};
use tree_hash::TreeHash;
use types::Slot;
use xatu_ethereum::beacon::{error, is_ssz, is_status};
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use super::Deriver;
use crate::{
    beacon::{Block, E, gloas_bid},
    convert::{root, ssz_hex},
    util::{count_consecutive_empty_bytes, hex0x, u64v},
};

pub(super) struct GloasBlob {
    pub(super) blob: Vec<u8>,
    pub(super) commitment: types::KzgCommitment,
}

pub(super) enum GloasBlobs {
    Found(Vec<GloasBlob>),
    Short { returned: usize, commitments: usize },
}

static UNAVAILABLE: std::sync::LazyLock<prometheus::CounterVec> = std::sync::LazyLock::new(|| {
    xatu_common::metrics::counter_vec(
        "xatu_cannon_beacon_blobs_unavailable_total",
        "Gloas blocks with blob commitments whose blobs the beacon node did not serve, by deriver and reason \
         (short: fewer blobs than commitments, not_found: 404). The execution transaction deriver writes its rows \
         with unknown blob sizes; the blob sidecar deriver retries the slot.",
        &["type", "network", "reason"],
    )
});

pub(super) fn count_unavailable_blobs(cannon_type: &str, network: &str, reason: &str) {
    UNAVAILABLE
        .with_label_values(&[cannon_type, network, reason])
        .inc();
}

// A block can commit to the same blob more than once, and some beacon nodes (Teku) return such a blob
// once, so when the counts differ each returned blob's commitment is computed and matched.
fn blobs_by_commitment(commitments: &[types::KzgCommitment], blobs: Vec<Vec<u8>>) -> Result<GloasBlobs> {
    let returned = blobs.len();
    if returned == commitments.len() {
        return Ok(GloasBlobs::Found(
            blobs
                .into_iter()
                .zip(commitments)
                .map(|(blob, commitment)| GloasBlob {
                    blob,
                    commitment: *commitment,
                })
                .collect(),
        ));
    }
    let short = GloasBlobs::Short {
        returned,
        commitments: commitments.len(),
    };
    if returned == 0 {
        return Ok(short);
    }
    let mut by_commitment = HashMap::with_capacity(returned);
    for blob in blobs {
        let bytes: &[u8; kzg::BYTES_PER_BLOB] = blob
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("beacon node returned a blob of {} bytes", blob.len()))?;
        let commitment = kzg_settings()?
            .blob_to_kzg_commitment(bytes)
            .map_err(|e| anyhow!("failed to compute blob kzg commitment: {e:?}"))?;
        by_commitment.insert(commitment, blob);
    }
    let matched: Option<Vec<GloasBlob>> = commitments
        .iter()
        .map(|commitment| {
            by_commitment.get(commitment).map(|blob| GloasBlob {
                blob: blob.clone(),
                commitment: *commitment,
            })
        })
        .collect();
    Ok(matched.map_or(short, GloasBlobs::Found))
}

fn kzg_settings() -> Result<&'static kzg::Kzg> {
    static KZG: std::sync::LazyLock<std::result::Result<kzg::Kzg, String>> = std::sync::LazyLock::new(|| {
        kzg::Kzg::new_from_trusted_setup_no_precomp(kzg::trusted_setup::TRUSTED_SETUP_BYTES)
            .map_err(|e| format!("{e:?}"))
    });
    KZG.as_ref()
        .map_err(|e| anyhow!("failed to load the kzg trusted setup: {e}"))
}
impl Deriver {
    pub(super) async fn fetch_blob_sidecars(
        &self,
        slot: u64,
    ) -> std::result::Result<Option<types::BlobSidecarList<E>>, eth2::Error> {
        let spec = match self.ctx.beacon.meta() {
            Ok(m) => Arc::clone(&m.spec),
            Err(_) => Arc::new(types::ChainSpec::mainnet()),
        };
        fetch_blob_sidecars(&self.ctx.beacon.client, &spec, slot).await
    }

    // Beacon nodes do not serve blob sidecars from Gloas, so blobs are rebuilt from the blobs endpoint and
    // the bid's commitments.
    pub(super) async fn gloas_blobs(
        &self,
        block: &Block,
        slot: u64,
    ) -> Result<std::result::Result<GloasBlobs, eth2::Error>> {
        let bid = gloas_bid(&block.block).context("failed to read execution payload bid")?;
        let commitments = &bid.blob_kzg_commitments;
        if commitments.is_empty() {
            return Ok(Ok(GloasBlobs::Found(Vec::new())));
        }
        let envelope = self
            .ctx
            .beacon
            .execution_payload_envelope(&slot.to_string())
            .await
            .context("failed to get execution payload envelope")?;
        if envelope.is_none() {
            return Ok(Ok(GloasBlobs::Found(Vec::new())));
        }
        let blobs = match self.ctx.beacon.blobs(&slot.to_string()).await {
            Ok(b) => b,
            Err(e) => return Ok(Err(e)),
        };
        let commitments = commitments.to_vec();
        tokio::task::spawn_blocking(xatu_common::logging::in_task_context_blocking(move || {
            blobs_by_commitment(&commitments, blobs)
        }))
        .await
        .context("blob commitment task failed")?
        .map(Ok)
    }

    async fn gloas_blob_sidecars(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let blobs = match self.gloas_blobs(block, slot).await {
            Ok(Ok(GloasBlobs::Found(b))) => b,
            Ok(Ok(GloasBlobs::Short {
                returned,
                commitments,
            })) => {
                if !self.blobs_retained(block, slot)? {
                    return Ok(Vec::new());
                }
                let network = self.ctx.beacon.network_name();
                count_unavailable_blobs(self.type_name(), network, "short");
                tracing::error!(
                    r#type = self.type_name(),
                    network,
                    slot,
                    returned,
                    commitments,
                    "Beacon node did not serve the blobs of a Gloas block; the blob sidecar deriver retries the slot until it does"
                );
                bail!("beacon node returned {returned} blobs for {commitments} commitments at slot {slot}");
            }
            Ok(Err(e)) if is_status(&e, &[404]) => {
                let none = self.no_blob_sidecars(block, slot, error(e));
                if none.is_err() {
                    count_unavailable_blobs(self.type_name(), self.ctx.beacon.network_name(), "not_found");
                }
                return none;
            }
            Ok(Err(e)) if is_status(&e, &[503]) => bail!("beacon node is syncing"),
            Ok(Err(e)) => {
                return Err(error(e))
                    .with_context(|| format!("failed to get beacon blob sidecars for slot {slot}"));
            }
            Err(e) => {
                return Err(e).with_context(|| format!("failed to get beacon blob sidecars for slot {slot}"));
            }
        };
        let ctx = &*self.ctx;
        let message = block.block.message();
        Ok(blobs
            .iter()
            .enumerate()
            .map(|(index, b)| {
                ctx.event(
                    Name::BeaconApiEthV1BeaconBlobSidecar,
                    D::EthV1BeaconBlockBlobSidecar(v1::BlobSidecar {
                        slot: u64v(slot),
                        blob: hex0x(&b.blob),
                        index: u64v(index as u64),
                        block_root: root(&block.root),
                        block_parent_root: root(&message.parent_root()),
                        proposer_index: u64v(message.proposer_index()),
                        kzg_commitment: ssz_hex(&b.commitment),
                        kzg_proof: hex0x(&[0u8; 48]),
                    }),
                    AD::EthV1BeaconBlobSidecar(cm::AdditionalEthV1BeaconBlobSidecarData {
                        epoch: ctx.epoch_v2(slot / ctx.slots_per_epoch()),
                        slot: ctx.slot_v2(slot),
                        data_size: u64v(b.blob.len() as u64),
                        versioned_hash: hex0x(b.commitment.calculate_versioned_hash().as_slice()),
                        data_empty_size: u64v(count_consecutive_empty_bytes(&b.blob, 4) as u64),
                        data_sha256: hex0x(&Sha256::digest(&b.blob)),
                    }),
                )
            })
            .collect())
    }

    pub(super) async fn blob_sidecars(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        if block.block.fork_name_unchecked().gloas_enabled() {
            return self.gloas_blob_sidecars(block, slot).await;
        }
        let sidecars = match self.fetch_blob_sidecars(slot).await {
            Ok(Some(s)) => s,
            Ok(None) => return self.no_blob_sidecars(block, slot, anyhow!("blob sidecars not found")),
            Err(e) if is_status(&e, &[404]) => return self.no_blob_sidecars(block, slot, error(e)),
            Err(e) if is_status(&e, &[503]) => bail!("beacon node is syncing"),
            Err(e) => {
                return Err(error(e))
                    .with_context(|| format!("failed to get beacon blob sidecars for slot {slot}"));
            }
        };
        let ctx = &*self.ctx;
        let spe = ctx.slots_per_epoch();
        Ok(sidecars
            .iter()
            .map(|s| {
                let header = &s.signed_block_header.message;
                let slot = header.slot.as_u64();
                let blob = &s.blob[..];
                ctx.event(
                    Name::BeaconApiEthV1BeaconBlobSidecar,
                    D::EthV1BeaconBlockBlobSidecar(v1::BlobSidecar {
                        slot: u64v(slot),
                        blob: hex0x(blob),
                        index: u64v(s.index),
                        block_root: root(&header.tree_hash_root()),
                        block_parent_root: root(&header.parent_root),
                        proposer_index: u64v(header.proposer_index),
                        kzg_commitment: ssz_hex(&s.kzg_commitment),
                        kzg_proof: ssz_hex(&s.kzg_proof),
                    }),
                    AD::EthV1BeaconBlobSidecar(cm::AdditionalEthV1BeaconBlobSidecarData {
                        epoch: ctx.epoch_v2(slot / spe),
                        slot: ctx.slot_v2(slot),
                        data_size: u64v(blob.len() as u64),
                        versioned_hash: hex0x(s.kzg_commitment.calculate_versioned_hash().as_slice()),
                        data_empty_size: u64v(count_consecutive_empty_bytes(blob, 4) as u64),
                        data_sha256: hex0x(&Sha256::digest(blob)),
                    }),
                )
            })
            .collect())
    }

    pub(super) fn blobs_retained(&self, block: &Block, slot: u64) -> Result<bool> {
        let meta = self.ctx.beacon.meta()?;
        let key = if block.block.fork_name_unchecked().fulu_enabled() {
            "MIN_EPOCHS_FOR_DATA_COLUMN_SIDECARS_REQUESTS"
        } else {
            "MIN_EPOCHS_FOR_BLOB_SIDECARS_REQUESTS"
        };
        let window = meta.spec_u64(key).ok_or_else(|| anyhow!("spec has no {key}"))?;
        let epoch = slot / meta.slots_per_epoch;
        Ok(epoch + window >= self.ctx.beacon.current_epoch())
    }

    fn no_blob_sidecars(
        &self,
        block: &Block,
        slot: u64,
        cause: anyhow::Error,
    ) -> Result<Vec<DecoratedEvent>> {
        let commitments = blob_commitments(block);
        if commitments == 0 || !self.blobs_retained(block, slot)? {
            return Ok(Vec::new());
        }
        Err(cause).with_context(|| {
            format!(
                "failed to get beacon blob sidecars for slot {slot}: block has {commitments} blob commitments"
            )
        })
    }
}

pub(super) fn blob_commitments(block: &Block) -> usize {
    if block.block.fork_name_unchecked().gloas_enabled() {
        return gloas_bid(&block.block).map_or(0, |bid| bid.blob_kzg_commitments.len());
    }
    match block.block.message().body().blob_kzg_commitments() {
        Ok(c) => c.len(),
        Err(_) => 0,
    }
}

async fn fetch_blob_sidecars(
    client: &eth2::BeaconNodeHttpClient,
    spec: &types::ChainSpec,
    slot: u64,
) -> std::result::Result<Option<types::BlobSidecarList<E>>, eth2::Error> {
    let block = BlockId::Slot(Slot::new(slot));
    let ssz = match client
        .get_response(client.get_blob_sidecars_path(block)?, |b| b.accept(Accept::Ssz))
        .await
        .optional()
    {
        Err(e) if is_status(&e, &[400, 406, 415, 500]) => None,
        other => match other? {
            Some(response) => Some(response),
            None => return Ok(None),
        },
    };
    if let Some(response) = ssz.filter(is_ssz) {
        let max = spec.max_blobs_per_block_within_fork(spec.fork_name_at_slot::<E>(Slot::new(slot)));
        let bytes = response.bytes().await?;
        if let Ok(sidecars) = types::BlobSidecarList::<E>::from_ssz_bytes(&bytes, max as usize) {
            return Ok(Some(sidecars));
        }
    }
    client
        .get_blob_sidecars::<E>(block, None, spec)
        .await
        .map(|r| r.map(eth2::BeaconResponse::into_data))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(seed: u8) -> (Vec<u8>, types::KzgCommitment) {
        let mut blob = vec![0u8; kzg::BYTES_PER_BLOB];
        for (i, element) in blob.chunks_mut(32).enumerate() {
            element[31] = seed.wrapping_add(i as u8);
        }
        let bytes: &[u8; kzg::BYTES_PER_BLOB] = blob.as_slice().try_into().unwrap();
        let commitment = kzg_settings().unwrap().blob_to_kzg_commitment(bytes).unwrap();
        (blob, commitment)
    }

    fn matched(commitments: &[types::KzgCommitment], blobs: &[&Vec<u8>]) -> Option<Vec<Vec<u8>>> {
        let sent = blobs.len();
        let blobs = blobs.iter().map(|b| (*b).clone()).collect();
        match blobs_by_commitment(commitments, blobs).unwrap() {
            GloasBlobs::Found(matched) => {
                for (m, c) in matched.iter().zip(commitments) {
                    assert_eq!(m.commitment, *c);
                }
                Some(matched.into_iter().map(|m| m.blob).collect())
            }
            GloasBlobs::Short {
                returned,
                commitments: committed,
            } => {
                assert_eq!((returned, committed), (sent, commitments.len()));
                None
            }
        }
    }

    #[test]
    fn blobs_match_commitments_when_a_block_commits_to_a_blob_twice() {
        let (a, commit_a) = blob(1);
        let (b, commit_b) = blob(2);
        let (c, commit_c) = blob(3);

        assert_eq!(
            matched(&[commit_a, commit_b], &[&a, &b]).unwrap(),
            vec![a.clone(), b.clone()]
        );
        assert_eq!(
            matched(&[commit_a, commit_b, commit_a, commit_c], &[&c, &a, &b]).unwrap(),
            vec![a.clone(), b.clone(), a.clone(), c]
        );
        assert_eq!(matched(&[commit_a, commit_b, commit_a], &[&a]), None);
        assert_eq!(matched(&[commit_a], &[]), None);
    }

    #[tokio::test]
    async fn blob_sidecars_fall_back_to_json_when_the_node_refuses_ssz() {
        use axum::{
            Router,
            http::{HeaderMap, StatusCode, header::ACCEPT},
            routing::get,
        };
        let app = Router::new().route(
            "/eth/v1/beacon/blob_sidecars/{block}",
            get(|headers: HeaderMap| async move {
                if headers
                    .get(ACCEPT)
                    .is_some_and(|v| v.as_bytes().starts_with(b"application/octet-stream"))
                {
                    (
                        StatusCode::BAD_REQUEST,
                        r#"{"code":400,"message":"Too many elements"}"#.to_string(),
                    )
                } else {
                    (StatusCode::OK, r#"{"data":[]}"#.to_string())
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = eth2::BeaconNodeHttpClient::new(
            sensitive_url::SensitiveUrl::parse(&format!("http://{addr}")).unwrap(),
            eth2::Timeouts::set_all(std::time::Duration::from_secs(5)),
        );
        let sidecars = fetch_blob_sidecars(&client, &types::ChainSpec::mainnet(), 11_717_632)
            .await
            .unwrap()
            .unwrap();
        assert!(sidecars.is_empty());
    }
}
