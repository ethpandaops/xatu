//! Decodes [EIP-8141] frame transactions (EIP-2718 type `0x06`), which alloy's transaction
//! envelopes leave out.
//!
//! [`decode`] reads every encoding the devnets running frame transactions have used. The payload
//! is `[chain_id, nonce_keys?, nonce_seq, sender, frames, signatures?, fees, blob_versioned_hashes]`:
//!
//! - `nonce_keys` ([EIP-8250] keyed nonces) is present when the second field is a list, and left
//!   out by encodings that use the account nonce without it;
//! - `signatures` is present in the signature-list encoding, whose hash is
//!   `keccak256(0x06 || payload)`, and absent in the proof-frame encoding, which carries signatures
//!   and other proofs in PROOF frames and is identified by a hash binding the signature hash to the
//!   proofs ([EIPs pull request 12714]).
//!
//! A transaction may also arrive in the [EIP-7594] network wrapper
//! `[payload, wrapper_version, blobs, commitments, cell_proofs]`.
//!
//! [EIP-8141]: https://eips.ethereum.org/EIPS/eip-8141
//! [EIP-8250]: https://eips.ethereum.org/EIPS/eip-8250
//! [EIP-7594]: https://eips.ethereum.org/EIPS/eip-7594
//! [EIPs pull request 12714]: https://github.com/ethereum/EIPs/pull/12714

use alloy_consensus::TxEip8141;
use alloy_eips::{
    eip7623::tokens_in_calldata,
    eip8141::constants::{
        FRAME_TX_DATA_TOKEN_STANDARD_COST, FRAME_TX_INTRINSIC_COST, FRAME_TX_PER_FRAME_COST,
        FRAME_TX_TOTAL_COST_FLOOR_PER_TOKEN, FRAME_TX_TYPE, TX_VALUE_COST,
    },
    eip8250::{KEYED_NONCE_ACCESS_COST, nonce_calldata},
};
use alloy_primitives::{Address, B256, Bytes, U256, keccak256};
use alloy_rlp::{Decodable, Encodable, Header, RlpDecodable, RlpEncodable};

/// The EIP-2718 type byte of a frame transaction.
pub const TX_TYPE: u8 = FRAME_TX_TYPE;

const GAS_PER_BLOB: u64 = 131_072;
const MODE_PROOF: u64 = 4;
const PROOF_COMMIT_FLAG: u64 = 0x8;
const PROOF_CLAIM_SIZE: usize = 64;

/// Why a transaction could not be decoded or priced.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a frame transaction")]
    NotFrameTransaction,
    #[error("{0}: {1}")]
    Rlp(&'static str, alloy_rlp::Error),
    #[error("frame transaction has trailing bytes")]
    TrailingBytes,
    #[error("frame transaction has {0} fields")]
    FieldCount(usize),
    #[error("frame transaction has no frames")]
    NoFrames,
    #[error("proof frame {index} has {len} data bytes")]
    ShortProofFrame { index: usize, len: usize },
    #[error("frame gas limits overflow")]
    GasOverflow,
    #[error("frame transaction has zero gas")]
    ZeroGas,
    #[error("gas price of a blob-carrying frame transaction needs the blob base fee")]
    BlobGasPrice,
    #[error("frame transaction max fee is below the required fee")]
    MaxFeeBelowRequired,
}

/// A decoded frame transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameTransaction {
    pub chain_id: U256,
    /// The keyed nonce domains, `None` when the encoding leaves the field out.
    pub nonce_keys: Option<Vec<U256>>,
    pub nonce_seq: u64,
    pub sender: Address,
    pub frames: Vec<Frame>,
    /// The RLP encoding of each signature entry, `None` in the proof-frame encoding.
    pub signatures: Option<Vec<Bytes>>,
    pub fees: Fees,
    pub blob_versioned_hashes: Vec<B256>,
    /// The transaction hash.
    pub hash: B256,
    /// The length of the typed envelope `0x06 || payload`, without any network wrapper.
    pub size: u64,
    /// The sidecar blobs, when the transaction came in the network wrapper.
    pub blobs: Option<Vec<Bytes>>,
    payload: Bytes,
}

/// A frame: `[mode, flags, target, limits, value, data]`. An empty target is the sender.
#[derive(Clone, Debug, PartialEq, Eq, RlpEncodable, RlpDecodable)]
pub struct Frame {
    pub mode: u64,
    pub flags: u64,
    pub target: Bytes,
    pub limits: Limits,
    pub value: U256,
    pub data: Bytes,
}

/// A frame's `[execution, state]` gas limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, RlpEncodable, RlpDecodable)]
pub struct Limits {
    pub execution: u64,
    pub state: u64,
}

/// `[max_fee, max_priority_fee_per_gas]`, where `max_fee` is the total wei budget, not a per-gas cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, RlpEncodable, RlpDecodable)]
pub struct Fees {
    pub max_fee: U256,
    pub max_priority_fee_per_gas: U256,
}

/// Decodes a typed frame transaction envelope, plain or in the network wrapper.
///
/// # Errors
///
/// When `raw` is not a well-formed frame transaction or has trailing bytes.
pub fn decode(raw: &[u8]) -> Result<FrameTransaction, Error> {
    let Some((&TX_TYPE, mut body)) = raw.split_first() else {
        return Err(Error::NotFrameTransaction);
    };
    let envelope = next_item(&mut body).map_err(rlp("frame transaction is not an RLP list"))?;
    if !body.is_empty() {
        return Err(Error::TrailingBytes);
    }
    let mut fields = list_payload(envelope).map_err(rlp("frame transaction is not an RLP list"))?;
    let (payload, blobs) = if fields.first().is_some_and(|b| *b >= alloy_rlp::EMPTY_LIST_CODE) {
        let wrapper = rlp("decoding frame transaction network wrapper");
        let payload = next_item(&mut fields).map_err(wrapper)?;
        u64::decode(&mut fields).map_err(wrapper)?;
        let blobs = Vec::<Bytes>::decode(&mut fields).map_err(wrapper)?;
        Vec::<Bytes>::decode(&mut fields).map_err(wrapper)?;
        Vec::<Bytes>::decode(&mut fields).map_err(wrapper)?;
        if !fields.is_empty() {
            return Err(Error::TrailingBytes);
        }
        (payload, Some(blobs))
    } else {
        (envelope, None)
    };
    let mut tx = decode_payload(payload)?;
    tx.blobs = blobs;
    Ok(tx)
}

fn decode_payload(payload: &[u8]) -> Result<FrameTransaction, Error> {
    let field = rlp;
    let mut fields = list_payload(payload).map_err(field("frame transaction payload"))?;
    let count = count_items(fields).map_err(field("frame transaction payload"))?;
    let chain_id = U256::decode(&mut fields).map_err(field("chain_id"))?;
    let nonce_keys = if fields.first().is_some_and(|b| *b >= alloy_rlp::EMPTY_LIST_CODE) {
        Some(Vec::<U256>::decode(&mut fields).map_err(field("nonce_keys"))?)
    } else {
        None
    };
    let fixed = 6 + usize::from(nonce_keys.is_some());
    let has_signatures = match count.checked_sub(fixed) {
        Some(0) => false,
        Some(1) => true,
        _ => return Err(Error::FieldCount(count)),
    };
    let nonce_seq = u64::decode(&mut fields).map_err(field("nonce_seq"))?;
    let sender = Address::decode(&mut fields).map_err(field("sender"))?;
    let frames = Vec::<Frame>::decode(&mut fields).map_err(field("frames"))?;
    let signatures = if has_signatures {
        let mut list = list_payload(next_item(&mut fields).map_err(field("signatures"))?)
            .map_err(field("signatures"))?;
        let mut signatures = Vec::new();
        while !list.is_empty() {
            signatures.push(Bytes::copy_from_slice(
                next_item(&mut list).map_err(field("signatures"))?,
            ));
        }
        Some(signatures)
    } else {
        None
    };
    let fees = Fees::decode(&mut fields).map_err(field("fees"))?;
    let blob_versioned_hashes = Vec::<B256>::decode(&mut fields).map_err(field("blob_versioned_hashes"))?;
    if frames.is_empty() {
        return Err(Error::NoFrames);
    }
    let hash = if has_signatures {
        typed_hash(payload)
    } else {
        identifying_hash(payload)?
    };
    Ok(FrameTransaction {
        chain_id,
        nonce_keys,
        nonce_seq,
        sender,
        frames,
        signatures,
        fees,
        blob_versioned_hashes,
        hash,
        size: payload.len() as u64 + 1,
        blobs: None,
        payload: Bytes::copy_from_slice(payload),
    })
}

/// The proof-frame encoding's hash: `keccak256(0x06 || rlp([signature_hash, keccak256(proof digests)]))`.
/// The signature hash is `keccak256(0x06 || payload)` with each PROOF frame's data replaced by
/// `rlp([claim, len(proof)])`, plus `keccak256(proof)` when the frame sets `PROOF_COMMIT_FLAG`.
fn identifying_hash(payload: &[u8]) -> Result<B256, Error> {
    let field = rlp("frames");
    let mut fields = raw_items(payload).map_err(field)?;
    let frames_index = fields
        .len()
        .checked_sub(3)
        .ok_or(Error::FieldCount(fields.len()))?;
    let mut frames = raw_items(&fields[frames_index]).map_err(field)?;
    let mut digests = Vec::new();
    for (index, raw) in frames.iter_mut().enumerate() {
        let frame = Frame::decode(&mut &raw[..]).map_err(field)?;
        if frame.mode != MODE_PROOF {
            continue;
        }
        if frame.data.len() < PROOF_CLAIM_SIZE {
            return Err(Error::ShortProofFrame {
                index,
                len: frame.data.len(),
            });
        }
        let (claim, proof) = frame.data.split_at(PROOF_CLAIM_SIZE);
        let digest = keccak256(proof);
        digests.extend_from_slice(digest.as_slice());
        let mut elided = vec![encoded(claim), encoded(&(proof.len() as u64))];
        if frame.flags & PROOF_COMMIT_FLAG != 0 {
            elided.push(encoded(digest.as_slice()));
        }
        let mut frame_fields = raw_items(raw).map_err(field)?;
        if let Some(data) = frame_fields.last_mut() {
            *data = list(&elided);
        }
        *raw = list(&frame_fields);
    }
    fields[frames_index] = list(&frames);
    let signature_hash = typed_hash(&list(&fields));
    let preimage = list(&[encoded(&signature_hash), encoded(&keccak256(&digests))]);
    Ok(typed_hash(&preimage))
}

impl FrameTransaction {
    /// The blob gas: `GAS_PER_BLOB` per versioned hash.
    #[must_use]
    pub fn blob_gas(&self) -> u64 {
        self.blob_versioned_hashes.len() as u64 * GAS_PER_BLOB
    }

    /// The total gas limit, `max_gas` in EIP-8141, derived from the transaction's fields alone.
    ///
    /// # Errors
    ///
    /// When a signature entry is not one EIP-8141 defines or the frame gas limits overflow.
    pub fn max_gas(&self) -> Result<u64, Error> {
        let mut limits = 0u64;
        for frame in &self.frames {
            limits = frame
                .limits
                .execution
                .checked_add(frame.limits.state)
                .and_then(|l| l.checked_add(limits))
                .ok_or(Error::GasOverflow)?;
        }
        if self.signatures.is_some() {
            let tx = TxEip8141::decode(&mut &self.payload[..]).map_err(rlp("signatures"))?;
            return match tx.gas_limit() {
                u64::MAX => Err(Error::GasOverflow),
                gas => Ok(gas),
            };
        }
        self.proof_frame_max_gas(limits)
    }

    fn proof_frame_max_gas(&self, frame_limits: u64) -> Result<u64, Error> {
        let nonce_data = nonce_calldata(self.nonce_keys.as_deref().unwrap_or_default(), self.nonce_seq);
        let keys = self.nonce_keys.as_ref().map_or(0, Vec::len) as u64;
        let mut base = FRAME_TX_INTRINSIC_COST + keys * KEYED_NONCE_ACCESS_COST;
        let mut tokens = tokens_in_calldata(&nonce_data);
        let mut floor_bytes = nonce_data.len() as u64;
        let mut state = 0u64;
        for frame in &self.frames {
            base += FRAME_TX_PER_FRAME_COST;
            if !frame.value.is_zero()
                && !frame.target.is_empty()
                && Address::left_padding_from(&frame.target[frame.target.len().saturating_sub(20)..])
                    != self.sender
            {
                base += TX_VALUE_COST;
            }
            state = state.wrapping_add(frame.limits.state);
            tokens += if frame.mode == MODE_PROOF && frame.data.len() >= PROOF_CLAIM_SIZE {
                let (claim, proof) = frame.data.split_at(PROOF_CLAIM_SIZE);
                tokens_in_calldata(claim) + 4 * proof.len() as u64
            } else {
                tokens_in_calldata(&frame.data)
            };
            floor_bytes += frame.data.len() as u64;
        }
        let standard = (base + FRAME_TX_DATA_TOKEN_STANDARD_COST * tokens)
            .checked_add(frame_limits)
            .ok_or(Error::GasOverflow)?;
        let floor = (base + FRAME_TX_TOTAL_COST_FLOOR_PER_TOKEN * 4 * floor_bytes).wrapping_add(state);
        Ok(standard.max(floor))
    }

    /// The per-gas price the transaction pays at `base_fee`, the `GASPRICE` opcode value:
    /// `base_fee + min(max_priority_fee_per_gas * max_gas, max_fee - max_gas * base_fee) / max_gas`.
    ///
    /// # Errors
    ///
    /// When [`Self::max_gas`] fails, the transaction carries blobs (their price needs the blob base
    /// fee), its gas is zero, or its `max_fee` cannot cover `max_gas` at `base_fee`.
    pub fn gas_price(&self, base_fee: U256) -> Result<U256, Error> {
        if !self.blob_versioned_hashes.is_empty() {
            return Err(Error::BlobGasPrice);
        }
        let gas = self.max_gas()?;
        if gas == 0 {
            return Err(Error::ZeroGas);
        }
        let gas = U256::from(gas);
        let budget = gas
            .checked_mul(base_fee)
            .and_then(|required| self.fees.max_fee.checked_sub(required))
            .ok_or(Error::MaxFeeBelowRequired)?;
        let priority = self.fees.max_priority_fee_per_gas.saturating_mul(gas).min(budget);
        Ok(priority / gas + base_fee)
    }

    /// The gas Nethermind reports for the transaction (daisugi-devnet-0): the sum of every frame's
    /// execution and state limits, saturating at `u64::MAX`.
    #[must_use]
    pub fn nethermind_gas(&self) -> u64 {
        self.frames.iter().fold(0u64, |total, frame| {
            total
                .saturating_add(frame.limits.execution)
                .saturating_add(frame.limits.state)
        })
    }

    /// The gas price Nethermind reports for the transaction at `base_fee` (daisugi-devnet-0):
    /// `min(max_fee / nethermind_gas, base_fee + max_priority_fee_per_gas)`, with `max_fee` itself when
    /// the gas is zero.
    #[must_use]
    pub fn nethermind_gas_price(&self, base_fee: U256) -> U256 {
        let gas = self.nethermind_gas();
        let max_fee_per_gas = if gas == 0 {
            self.fees.max_fee
        } else {
            self.fees.max_fee / U256::from(gas)
        };
        base_fee
            .saturating_add(self.fees.max_priority_fee_per_gas)
            .min(max_fee_per_gas)
    }
}

fn rlp(context: &'static str) -> impl Fn(alloy_rlp::Error) -> Error + Copy {
    move |e| Error::Rlp(context, e)
}

fn typed_hash(payload: &[u8]) -> B256 {
    let mut preimage = Vec::with_capacity(payload.len() + 1);
    preimage.push(TX_TYPE);
    preimage.extend_from_slice(payload);
    keccak256(preimage)
}

fn encoded<T: Encodable + ?Sized>(value: &T) -> Vec<u8> {
    alloy_rlp::encode(value)
}

fn list<T: AsRef<[u8]>>(items: &[T]) -> Vec<u8> {
    let payload_length = items.iter().map(|i| i.as_ref().len()).sum();
    let mut out = Vec::with_capacity(payload_length + 9);
    Header {
        list: true,
        payload_length,
    }
    .encode(&mut out);
    for item in items {
        out.extend_from_slice(item.as_ref());
    }
    out
}

fn next_item<'a>(buf: &mut &'a [u8]) -> alloy_rlp::Result<&'a [u8]> {
    let start = *buf;
    let header = Header::decode(buf)?;
    if buf.len() < header.payload_length {
        return Err(alloy_rlp::Error::InputTooShort);
    }
    *buf = &buf[header.payload_length..];
    Ok(&start[..start.len() - buf.len()])
}

fn list_payload(mut item: &[u8]) -> alloy_rlp::Result<&[u8]> {
    let payload = Header::decode_bytes(&mut item, true)?;
    if item.is_empty() {
        Ok(payload)
    } else {
        Err(alloy_rlp::Error::UnexpectedLength)
    }
}

fn raw_items(item: &[u8]) -> alloy_rlp::Result<Vec<Vec<u8>>> {
    let mut payload = list_payload(item)?;
    let mut items = Vec::new();
    while !payload.is_empty() {
        items.push(next_item(&mut payload)?.to_vec());
    }
    Ok(items)
}

fn count_items(mut payload: &[u8]) -> alloy_rlp::Result<usize> {
    let mut count = 0;
    while !payload.is_empty() {
        next_item(&mut payload)?;
        count += 1;
    }
    Ok(count)
}
