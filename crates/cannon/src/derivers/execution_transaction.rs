use std::collections::HashMap;

use alloy_consensus::{Transaction as _, TxEnvelope, transaction::SignerRecoverable};
use alloy_eips::{
    Typed2718,
    eip2718::{Decodable2718, Eip2718Error},
};
use anyhow::{Context, Result, anyhow, bail};
use ssz::Encode;
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use super::{Deriver, payload_parts};
use crate::{
    beacon::{Block, err, is_status},
    util::{count_consecutive_empty_bytes, hex0x, kzg_to_versioned_hash, u32v, u64v},
};

type BlobSizes = HashMap<[u8; 32], (usize, usize)>;
impl Deriver {
    async fn resolve_blob_sizes(&self, block: &Block, slot: u64) -> Result<Option<BlobSizes>> {
        let fork = block.block.fork_name_unchecked();
        if !fork.deneb_enabled() {
            return Ok(Some(HashMap::new()));
        }
        if fork.gloas_enabled() {
            return Ok(match self.gloas_blobs(block, slot).await {
                Ok(Ok(blobs)) => Some(
                    blobs
                        .iter()
                        .map(|b| {
                            (
                                kzg_to_versioned_hash(&b.commitment.as_ssz_bytes()),
                                (b.blob.len(), count_consecutive_empty_bytes(&b.blob, 4)),
                            )
                        })
                        .collect(),
                ),
                _ => None,
            });
        }
        let commitments = match block.block.message().body().blob_kzg_commitments() {
            Ok(c) => c.len(),
            Err(_) => 0,
        };
        let unavailable_if_pruned = |cause: anyhow::Error| -> Result<Option<BlobSizes>> {
            match self.blobs_retained(block, slot) {
                Err(e) => Err(anyhow!("{cause}: {e}")),
                Ok(true) => Err(cause),
                Ok(false) => Ok(None),
            }
        };
        let sidecars = match self.fetch_blob_sidecars(slot).await {
            Ok(Some(s)) => s,
            Ok(None) => return unavailable_if_pruned(anyhow!("blob sidecars not found")),
            Err(e) if is_status(&e, &[400, 404]) => return unavailable_if_pruned(err(e)),
            Err(e) => {
                return Err(err(e))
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
                        kzg_to_versioned_hash(&s.kzg_commitment.as_ssz_bytes()),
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
        let event = |t, index: usize, size: String, call_data_size: String, blob_size, blob_empty_size| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockExecutionTransaction,
                D::EthV2BeaconBlockExecutionTransaction(t),
                AD::EthV2BeaconBlockExecutionTransaction(
                    cm::AdditionalEthV2BeaconBlockExecutionTransactionData {
                        block: Some(id.clone()),
                        position_in_block: u64v(index as u64),
                        size,
                        call_data_size,
                        blob_sidecars_size: blob_size,
                        blob_sidecars_empty_size: blob_empty_size,
                    },
                ),
            )
        };
        for (index, raw) in transactions.into_iter().enumerate() {
            let tx = match TxEnvelope::decode_2718(&mut &raw[..]) {
                Ok(tx) => tx,
                Err(Eip2718Error::UnexpectedType(ty)) => {
                    if let Some((t, size)) = frame_transaction(raw, ty, index, base_fee, chain_id) {
                        events.push(event(t, index, size, String::new(), "0".into(), "0".into()));
                    }
                    continue;
                }
                Err(e) => bail!("failed to unmarshal transaction: {e}"),
            };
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
            events.push(event(
                t,
                index,
                raw.len().to_string(),
                tx.input().len().to_string(),
                size,
                empty,
            ));
        }
        Ok(events)
    }
}

fn frame_transaction(
    raw: &[u8],
    ty: u8,
    position: usize,
    base_fee: alloy_primitives::U256,
    chain_id: u64,
) -> Option<(v1::Transaction, String)> {
    let frame = match xatu_frametx::decode(raw) {
        Ok(frame) => frame,
        Err(e) => {
            tracing::warn!(
                error = %e,
                r#type = ty,
                position,
                hash = %hex0x(alloy_primitives::keccak256(raw).as_slice()),
                "Skipping transaction of unsupported type"
            );
            return None;
        }
    };
    let t = v1::Transaction {
        nonce: u64v(frame.nonce_seq),
        gas: u64v(frame.nethermind_gas()),
        gas_price: frame.nethermind_gas_price(base_fee).to_string(),
        gas_tip_cap: frame.fees.max_priority_fee_per_gas.to_string(),
        from: frame.sender.to_checksum(None),
        hash: hex0x(frame.hash.as_slice()),
        chain_id: chain_id.to_string(),
        r#type: u32v(u32::from(xatu_frametx::TX_TYPE)),
        ..Default::default()
    };
    Some((t, frame.size.to_string()))
}

#[cfg(test)]
mod tests {
    use alloy_primitives::{U256, hex};
    use serde::Deserialize;

    use super::frame_transaction;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Block {
        base_fee_per_gas: String,
        transactions: Vec<String>,
        frame_transactions: Vec<Frame>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Frame {
        transaction_index: String,
        hash: String,
        from: String,
        nonce: String,
        gas: String,
        gas_price: String,
        max_priority_fee_per_gas: String,
    }

    fn quantity(hex: &str) -> u64 {
        u64::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap_or(u64::MAX)
    }

    #[test]
    fn frame_transactions_carry_the_execution_client_fields() {
        let block: Block = serde_json::from_str(include_str!("../../testdata/daisugi-devnet-0-7104.json"))
            .unwrap_or_else(|e| unreachable!("fixture: {e}"));
        let base_fee = U256::from(quantity(&block.base_fee_per_gas));
        assert_eq!(block.frame_transactions.len(), 7);
        for want in &block.frame_transactions {
            let index = usize::try_from(quantity(&want.transaction_index)).unwrap_or(usize::MAX);
            let raw = hex::decode(&block.transactions[index]).unwrap_or_default();
            let Some((tx, size)) = frame_transaction(&raw, 6, index, base_fee, 0x29d1_03d8) else {
                unreachable!("frame transaction {index}")
            };
            assert_eq!(tx.hash, want.hash);
            assert_eq!(tx.from.to_lowercase(), want.from);
            assert_eq!(tx.nonce.map(|n| n.value), Some(quantity(&want.nonce)));
            assert_eq!(tx.gas.map(|g| g.value), Some(quantity(&want.gas)));
            assert_eq!(tx.gas_price, quantity(&want.gas_price).to_string());
            assert_eq!(
                tx.gas_tip_cap,
                quantity(&want.max_priority_fee_per_gas).to_string()
            );
            assert_eq!(tx.chain_id, "701563864");
            assert_eq!(tx.r#type.map(|t| t.value), Some(6));
            assert_eq!(
                (
                    tx.gas_fee_cap.as_str(),
                    tx.to.as_str(),
                    tx.value.as_str(),
                    tx.input.as_str()
                ),
                ("", "", "", "")
            );
            assert_eq!(size, raw.len().to_string());
        }
    }

    #[test]
    fn undecodable_transactions_are_skipped() {
        assert!(frame_transaction(&[0x7f, 0xc0], 0x7f, 0, U256::from(7), 1).is_none());
    }
}
