use std::collections::HashMap;

use alloy_consensus::{Transaction as _, TxEnvelope, TxType, transaction::SignerRecoverable};
use alloy_eips::{Typed2718, eip2718::Decodable2718, eip7840::BlobParams};
use alloy_primitives::{B256, U256};
use anyhow::{Context, Result, anyhow, bail};
use types::Epoch;
use xatu_common::output::SinkErrorLimiter;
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
    beacon::{Block, err, is_status},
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
                    return Err(err(e))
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
        let meta = ctx.beacon.meta()?;
        let chain_id = meta.deposit_chain_id;
        if chain_id == 0 {
            bail!("failed to get chain ID from beacon node metadata");
        }
        let (transactions, base_fee, excess_blob_gas): (Vec<&[u8]>, _, _) = if let Some(e) = &envelope {
            let p = &e.message.payload;
            (
                p.transactions.iter().map(|t| &t[..]).collect(),
                p.base_fee_per_gas,
                Some(p.excess_blob_gas),
            )
        } else {
            let p =
                payload_parts(&block.block).ok_or_else(|| anyhow!("failed to get execution transactions"))?;
            (
                p.transactions.iter().map(|t| &t[..]).collect(),
                p.base_fee,
                p.excess_blob_gas,
            )
        };
        let blob_base_fee = excess_blob_gas.and_then(|excess| {
            let max_blobs = meta.max_blobs_per_block(Epoch::new(slot / meta.slots_per_epoch))?;
            blob_base_fee(max_blobs, excess)
        });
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
            let tx = match decode_transaction(raw)? {
                Decoded::Transaction(tx) => tx,
                Decoded::UnsupportedType(ty) => {
                    let frame = frame_transaction(raw, ty, index, base_fee, blob_base_fee, chain_id);
                    if let Some((t, size, hashes)) = frame {
                        let (blob_size, blob_empty) = blob_sidecar_sizes(&hashes, sizes.as_ref());
                        events.push(event(t, index, size, String::new(), blob_size, blob_empty));
                    }
                    continue;
                }
            };
            let from = tx
                .recover_signer()
                .map_err(|e| anyhow!("failed to get transaction sender: {e}"))?;
            let ty = tx.ty();
            let gas_price: U256 = match ty {
                0 | 1 => U256::from(tx.gas_price().unwrap_or_default()),
                2..=4 => {
                    let tip = U256::from(tx.max_priority_fee_per_gas().unwrap_or_default());
                    let cap = U256::from(tx.max_fee_per_gas());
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
                t.blob_gas = u64v(hashes.len() as u64 * 131_072);
                t.blob_gas_fee_cap = tx.max_fee_per_blob_gas().unwrap_or_default().to_string();
                t.blob_hashes = hashes.iter().map(|h| hex0x(h.as_slice())).collect();
                (size, empty) = blob_sidecar_sizes(hashes, sizes.as_ref());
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

enum Decoded {
    Transaction(Box<TxEnvelope>),
    UnsupportedType(u8),
}

fn decode_transaction(raw: &[u8]) -> Result<Decoded> {
    if let [ty @ 0..=0x7f, _, ..] = raw
        && !matches!(TxType::try_from(*ty), Ok(t) if t != TxType::Legacy)
    {
        return Ok(Decoded::UnsupportedType(*ty));
    }
    TxEnvelope::decode_2718(&mut &raw[..])
        .map(|tx| Decoded::Transaction(Box::new(tx)))
        .map_err(|e| anyhow!("failed to unmarshal transaction: {e}"))
}

fn frame_transaction(
    raw: &[u8],
    ty: u8,
    position: usize,
    base_fee: U256,
    blob_base_fee: Option<U256>,
    chain_id: u64,
) -> Option<(v1::Transaction, String, Vec<B256>)> {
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
    let blob_base_fee = match blob_base_fee {
        _ if frame.blob_versioned_hashes.is_empty() => U256::ZERO,
        Some(fee) => fee,
        None => {
            tracing::warn!(
                transaction = %hex0x(frame.hash.as_slice()),
                "Skipping blob-carrying frame transaction without a known blob base fee"
            );
            return None;
        }
    };
    let gas = frame
        .max_gas()
        .and_then(|gas| Ok((gas, frame.gas_price(base_fee, blob_base_fee)?)));
    let (gas, gas_price) = match gas {
        Ok(gas) => gas,
        Err(e) => {
            tracing::warn!(
                error = %e,
                transaction = %hex0x(frame.hash.as_slice()),
                "Skipping frame transaction whose gas cannot be derived"
            );
            return None;
        }
    };
    let mut t = v1::Transaction {
        nonce: u64v(frame.nonce_seq),
        gas: u64v(gas),
        gas_price: gas_price.to_string(),
        gas_tip_cap: frame.fees.max_priority_fee_per_gas.to_string(),
        from: frame.sender.to_checksum(None),
        hash: hex0x(frame.hash.as_slice()),
        chain_id: chain_id.to_string(),
        r#type: u32v(u32::from(xatu_frametx::TX_TYPE)),
        ..Default::default()
    };
    if !frame.blob_versioned_hashes.is_empty() {
        t.blob_gas = u64v(frame.blob_gas());
        t.blob_hashes = frame
            .blob_versioned_hashes
            .iter()
            .map(|h| hex0x(h.as_slice()))
            .collect();
    }
    Some((t, frame.size.to_string(), frame.blob_versioned_hashes))
}

fn blob_base_fee(max_blobs_per_block: u64, excess_blob_gas: u64) -> Option<U256> {
    [
        BlobParams::cancun(),
        BlobParams::prague(),
        BlobParams::bpo1(),
        BlobParams::bpo2(),
    ]
    .into_iter()
    .find(|p| p.max_blob_count == max_blobs_per_block)
    .map(|p| U256::from(p.calc_blob_fee(excess_blob_gas)))
}

fn blob_sidecar_sizes(hashes: &[B256], sizes: Option<&BlobSizes>) -> (String, String) {
    let mut total = 0;
    let mut total_empty = 0;
    for h in hashes {
        let Some((s, e)) = sizes.and_then(|s| s.get(&h.0)) else {
            return (String::new(), String::new());
        };
        total += s;
        total_empty += e;
    }
    (total.to_string(), total_empty.to_string())
}

#[cfg(test)]
mod tests {
    use alloy_primitives::{U256, hex};

    use super::{Decoded, blob_base_fee, decode_transaction, frame_transaction};

    const DYNAMIC_FEE_TX: &str = "02f8698501a5cdc3058293490e0e825208944d713ded9ad1cf80e4a439f168fd79e8504536e28080c001a06501dfe3910a599a5d92368f8d64f9ce72d675a31ff436b8f3e8cebe881bb7e6a0419df4095d204b3f719ba942313621a1c3fe7e372208b600dba89d1ea1468ae5";
    const FRAME_TX: &str = "06f8e18501a5cdc305c08301717f9487f4e342fa4a02ba22d2cceaf889e74897d464cef866ca010380c4821388808080de02049420a518a530f6c882288b7eb134d5a67a02e7908cc4827530808080dc02049420a518a530f6c882288b7eb134d5a67a02e7908cc201808080de02809420a518a530f6c882288b7eb134d5a67a02e7908cc4827530808080f848f846018080b84101257063ab5e3dc0bbbb13cd3a82121e324232051af202968a1686a0e5f4b028eb32623a330d787d0a9160a7a26a98c2b968960036daa5040278014fd03edd0ef3cd8705e28155b2e8008477359400c0";

    #[test]
    fn frame_transactions_carry_the_execution_client_fields() {
        let raw = hex::decode(FRAME_TX).unwrap_or_default();
        let Some((tx, size, _)) = frame_transaction(&raw, 6, 31, U256::from(7), None, 0x1_a5cd_c305) else {
            unreachable!("frame transaction")
        };
        assert_eq!(
            tx.hash,
            "0xf855ff365dc91ce3c2c928c49a6854cb31d177ea3b7f12145aa3b8468a204bcc"
        );
        assert_eq!(tx.from, "0x87F4e342FA4a02bA22D2CCeaF889E74897d464cE");
        assert_eq!(tx.nonce.map(|n| n.value), Some(0x1717f));
        assert_eq!(tx.gas.map(|g| g.value), Some(0x14385));
        assert_eq!(tx.gas_price, "2000000007");
        assert_eq!(tx.gas_tip_cap, "2000000000");
        assert_eq!(tx.chain_id, "7076692741");
        assert_eq!(tx.r#type.map(|t| t.value), Some(6));
        assert_eq!(
            (tx.gas_fee_cap.as_str(), tx.to.as_str(), tx.value.as_str()),
            ("", "", "")
        );
        assert_eq!(tx.input, "");
        assert_eq!(size, raw.len().to_string());
    }

    #[test]
    fn transactions_of_types_alloy_lacks_are_set_aside_by_type_byte() {
        let frame = hex::decode(FRAME_TX).unwrap_or_default();
        assert!(matches!(
            decode_transaction(&frame),
            Ok(Decoded::UnsupportedType(6))
        ));
        assert!(matches!(
            decode_transaction(&[0x7f, 0xc0]),
            Ok(Decoded::UnsupportedType(0x7f))
        ));
        assert!(matches!(
            decode_transaction(&[0x00, 0xc0]),
            Ok(Decoded::UnsupportedType(0))
        ));
        let dynamic_fee = hex::decode(DYNAMIC_FEE_TX).unwrap_or_default();
        assert!(matches!(
            decode_transaction(&dynamic_fee),
            Ok(Decoded::Transaction(_))
        ));
        assert!(decode_transaction(&[0x06]).is_err());
        assert!(decode_transaction(&dynamic_fee[..dynamic_fee.len() - 1]).is_err());
    }

    #[test]
    fn undecodable_and_unpriceable_frame_transactions_are_skipped() {
        assert!(frame_transaction(&[0x7f, 0xc0], 0x7f, 0, U256::from(7), None, 1).is_none());
        let raw = hex::decode(FRAME_TX).unwrap_or_default();
        assert!(frame_transaction(&raw, 6, 0, U256::from(u64::MAX), None, 1).is_none());
    }

    const BLOB_FRAME_TX: &str = "06f9014301c007941111111111111111111111111111111111111111f8f8f8610380942222222222222222222222222222222222222222c4821f408080b842000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000000001f8610380942222222222222222222222222222222222222222c4821f408080b842000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000030002cf010380c58301388080808412345678e10280943333333333333333333333333333333333333333c48275308080830080ffce880de0b6b3a7640000843b9aca00e1a0010657f37554c781402a22917dee2f75def7ab966d7b770905398eba3c444014";

    #[test]
    fn blob_carrying_frame_transactions_pay_the_blob_base_fee() {
        assert_eq!(
            blob_base_fee(21, 346_601_504),
            Some(U256::from(7_628_586_369_402u64))
        );
        assert_eq!(blob_base_fee(21, 0), Some(U256::from(1)));
        assert_eq!(blob_base_fee(48, 0), None);

        let raw = hex::decode(BLOB_FRAME_TX).unwrap_or_default();
        let fee = blob_base_fee(21, 346_601_504);
        let Some((tx, _, hashes)) = frame_transaction(&raw, 6, 0, U256::from(7), fee, 1) else {
            unreachable!("blob-carrying frame transaction")
        };
        assert_eq!(tx.gas.map(|g| g.value), Some(140_612));
        assert_eq!(tx.gas_price, "753331079");
        assert_eq!(tx.blob_gas.map(|g| g.value), Some(131_072));
        assert_eq!(tx.blob_gas_fee_cap, "");
        assert_eq!(
            tx.blob_hashes,
            vec!["0x010657f37554c781402a22917dee2f75def7ab966d7b770905398eba3c444014".to_string()]
        );
        assert_eq!(hashes.len(), 1);
        assert!(frame_transaction(&raw, 6, 0, U256::from(7), None, 1).is_none());
    }
}
