use std::collections::HashMap;

use alloy_consensus::{Transaction as _, TxEnvelope, transaction::SignerRecoverable};
use alloy_eips::{Typed2718, eip2718::Decodable2718};
use anyhow::{Context, Result, anyhow, bail};
use xatu_common::output::SinkErrorLimiter;
use xatu_ethereum::beacon::{error, is_status};
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use super::{
    Deriver,
    blob_sidecar::{GloasBlobs, blob_commitments, count_unavailable_blobs},
    payload_parts,
};
use crate::{
    beacon::Block,
    util::{count_consecutive_empty_bytes, hex0x, u32v, u64v},
};

type BlobSizes = HashMap<[u8; 32], (usize, usize)>;

static UNAVAILABLE_LOG: std::sync::LazyLock<SinkErrorLimiter> =
    std::sync::LazyLock::new(SinkErrorLimiter::default);

impl Deriver {
    async fn resolve_blob_sizes(&self, block: &Block, slot: u64) -> Result<Option<BlobSizes>> {
        let fork = block.block.fork_name_unchecked();
        if !fork.deneb_enabled() {
            return Ok(Some(HashMap::new()));
        }
        let unavailable_if_pruned = |cause: anyhow::Error| -> Result<Option<BlobSizes>> {
            match self.blobs_retained(block, slot) {
                Err(e) => Err(anyhow!("{cause}: {e}")),
                Ok(true) => Err(cause),
                Ok(false) => Ok(None),
            }
        };
        if fork.gloas_enabled() {
            let (reason, returned, commitments) = match self
                .gloas_blobs(block, slot)
                .await
                .with_context(|| format!("failed to get beacon blobs for slot {slot}"))?
            {
                Ok(GloasBlobs::Found(blobs)) => {
                    return Ok(Some(
                        blobs
                            .iter()
                            .map(|b| {
                                (
                                    b.commitment.calculate_versioned_hash().0,
                                    (b.blob.len(), count_consecutive_empty_bytes(&b.blob, 4)),
                                )
                            })
                            .collect(),
                    ));
                }
                Ok(GloasBlobs::Short {
                    returned,
                    commitments,
                }) => ("short", returned, commitments),
                Err(e) if is_status(&e, &[400, 404]) => ("not_found", 0, blob_commitments(block)),
                Err(e) => {
                    return Err(error(e))
                        .with_context(|| format!("failed to get beacon blobs for slot {slot}"));
                }
            };
            let network = self.ctx.beacon.network_name();
            count_unavailable_blobs(self.type_name(), network, reason);
            if let Some(suppressed) = UNAVAILABLE_LOG.allow() {
                tracing::warn!(
                    r#type = self.type_name(),
                    network,
                    slot,
                    returned,
                    commitments,
                    reason,
                    suppressed,
                    "Beacon node did not serve the blobs of a Gloas block, writing its transactions with unknown blob sizes"
                );
            }
            return Ok(None);
        }
        let commitments = blob_commitments(block);
        let sidecars = match self.fetch_blob_sidecars(slot).await {
            Ok(Some(s)) => s,
            Ok(None) => return unavailable_if_pruned(anyhow!("blob sidecars not found")),
            Err(e) if is_status(&e, &[400, 404]) => return unavailable_if_pruned(error(e)),
            Err(e) => {
                return Err(error(e))
                    .with_context(|| format!("failed to get beacon block blob sidecars for slot {slot}"));
            }
        };
        if sidecars.len() < commitments {
            return unavailable_if_pruned(anyhow!(
                "beacon node returned {} blob sidecars for {commitments} commitments",
                sidecars.len()
            ));
        }
        Ok(Some(
            sidecars
                .iter()
                .map(|s| {
                    (
                        s.kzg_commitment.calculate_versioned_hash().0,
                        (s.blob.len(), count_consecutive_empty_bytes(&s.blob[..], 4)),
                    )
                })
                .collect(),
        ))
    }

    pub(super) async fn execution_transactions(
        &self,
        block: &Block,
        slot: u64,
    ) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let id = ctx.block_identifier(block);
        let sizes = self.resolve_blob_sizes(block, slot).await?;
        let envelope = if block.block.fork_name_unchecked().gloas_enabled() {
            match self.envelope(slot).await? {
                Some(e) => Some(e),
                None => return Ok(Vec::new()),
            }
        } else {
            None
        };
        let chain_id = ctx.beacon.meta()?.deposit_chain_id;
        if chain_id == 0 {
            bail!("failed to get chain ID from beacon node metadata");
        }
        let (transactions, base_fee): (Vec<&[u8]>, _) = if let Some(e) = &envelope {
            let p = &e.message.payload;
            (
                p.transactions.iter().map(|t| &t[..]).collect(),
                p.base_fee_per_gas,
            )
        } else {
            let p =
                payload_parts(&block.block).ok_or_else(|| anyhow!("failed to get execution transactions"))?;
            (p.transactions.iter().map(|t| &t[..]).collect(), p.base_fee)
        };
        let mut events = Vec::new();
        for (index, raw) in transactions.into_iter().enumerate() {
            let tx = TxEnvelope::decode_2718(&mut &raw[..])
                .map_err(|e| anyhow!("failed to unmarshal transaction: {e}"))?;
            let from = tx
                .recover_signer()
                .map_err(|e| anyhow!("failed to get transaction sender: {e}"))?;
            let ty = tx.ty();
            let gas_price: alloy_primitives::U256 = match ty {
                0 | 1 => alloy_primitives::U256::from(tx.gas_price().unwrap_or_default()),
                2..=4 => {
                    let tip = alloy_primitives::U256::from(tx.max_priority_fee_per_gas().unwrap_or_default());
                    let cap = alloy_primitives::U256::from(tx.max_fee_per_gas());
                    (base_fee + tip).min(cap)
                }
                other => bail!("failed to get transaction gas price: unknown transaction type: {other}"),
            };
            let tip_cap = tx
                .max_priority_fee_per_gas()
                .unwrap_or_else(|| tx.max_fee_per_gas());
            let mut t = v1::Transaction {
                nonce: u64v(tx.nonce()),
                gas: u64v(tx.gas_limit()),
                gas_price: gas_price.to_string(),
                gas_tip_cap: tip_cap.to_string(),
                gas_fee_cap: tx.max_fee_per_gas().to_string(),
                to: tx.to().map_or_else(String::new, |a| a.to_checksum(None)),
                from: from.to_checksum(None),
                value: tx.value().to_string(),
                input: alloy_primitives::hex::encode(tx.input()),
                hash: hex0x(tx.tx_hash().as_slice()),
                chain_id: chain_id.to_string(),
                r#type: u32v(u32::from(ty)),
                ..Default::default()
            };
            let (mut size, mut empty) = ("0".to_string(), "0".to_string());
            if ty == 3 {
                let hashes = tx.blob_versioned_hashes().unwrap_or_default();
                if hashes.is_empty() {
                    tracing::warn!(transaction = %hex0x(tx.tx_hash().as_slice()), "no versioned hashes for type 3 transaction");
                }
                let mut total = 0;
                let mut total_empty = 0;
                let mut missing = false;
                for h in hashes {
                    match sizes.as_ref().and_then(|s| s.get(&h.0)) {
                        Some((s, e)) => {
                            total += s;
                            total_empty += e;
                        }
                        None => missing = true,
                    }
                }
                if missing {
                    size = String::new();
                    empty = String::new();
                } else {
                    size = total.to_string();
                    empty = total_empty.to_string();
                }
                t.blob_gas = u64v(hashes.len() as u64 * 131_072);
                t.blob_gas_fee_cap = tx.max_fee_per_blob_gas().unwrap_or_default().to_string();
                t.blob_hashes = hashes.iter().map(|h| hex0x(h.as_slice())).collect();
            }
            if ty == 4 {
                t.authorization_list = tx
                    .authorization_list()
                    .unwrap_or_default()
                    .iter()
                    .map(|a| v1::SetCodeAuthorization {
                        chain_id: a.chain_id().to_string(),
                        address: a.address().to_checksum(None),
                        nonce: u64v(a.nonce()),
                        authority: a
                            .recover_authority()
                            .map_or_else(|_| String::new(), |x| x.to_checksum(None)),
                    })
                    .collect();
            }
            events.push(ctx.event(
                Name::BeaconApiEthV2BeaconBlockExecutionTransaction,
                D::EthV2BeaconBlockExecutionTransaction(t),
                AD::EthV2BeaconBlockExecutionTransaction(
                    cm::AdditionalEthV2BeaconBlockExecutionTransactionData {
                        block: Some(id.clone()),
                        position_in_block: u64v(index as u64),
                        size: raw.len().to_string(),
                        call_data_size: tx.input().len().to_string(),
                        blob_sidecars_size: size,
                        blob_sidecars_empty_size: empty,
                    },
                ),
            ));
        }
        Ok(events)
    }
}
