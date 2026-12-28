//! Decodes [EIP-8141] frame transactions (EIP-2718 type `0x06`), which alloy's transaction
//! envelopes leave out.
//!
//! [`decode`] reads two encodings:
//!
//! - the proof-frame encoding of [EIP-8141] at [`19ca3abf`],
//!   `[chain_id, nonce_keys, nonce, sender, frames, fees, blob_versioned_hashes]` with
//!   `nonce_keys` reserved and empty, which carries signatures and other proofs in PROOF (mode 3)
//!   frames and is identified by its signature hash, a SHAKE256 hash that leaves the proofs out;
//! - the earlier signature-list encoding,
//!   `[chain_id, nonce_keys?, nonce_seq, sender, frames, signatures, fees, blob_versioned_hashes]`,
//!   whose hash is `keccak256(0x06 || payload)`. `nonce_keys` ([EIP-8250] keyed nonces) is present
//!   when the second field is a list. Mode 3 is [EIP-7906]'s ASSERT there, and its data is priced
//!   like any other frame's.
//!
//! A transaction may also arrive in the [EIP-7594] network wrapper
//! `[payload, wrapper_version, blobs, commitments, cell_proofs]`.
//!
//! [EIP-8141]: https://eips.ethereum.org/EIPS/eip-8141
//! [EIP-8250]: https://eips.ethereum.org/EIPS/eip-8250
//! [EIP-7594]: https://eips.ethereum.org/EIPS/eip-7594
//! [`19ca3abf`]: https://github.com/ethereum/EIPs/blob/19ca3abf/EIPS/eip-8141.md
//! [EIP-7906]: https://eips.ethereum.org/EIPS/eip-7906

use alloy_consensus::TxEip8141;
use alloy_eips::{
    eip7623::tokens_in_calldata,
    eip8141::constants::{
        FRAME_TX_DATA_TOKEN_STANDARD_COST, FRAME_TX_INTRINSIC_COST, FRAME_TX_PER_FRAME_COST,
        FRAME_TX_TOTAL_COST_FLOOR_PER_TOKEN, FRAME_TX_TYPE, TX_VALUE_COST,
    },
};
use alloy_primitives::{Address, B256, Bytes, U256, address, keccak256};
use alloy_rlp::{Decodable, Encodable, Header, RlpDecodable, RlpEncodable};
use sha3::{
    Shake256,
    digest::{ExtendableOutput, Update, XofReader},
};

/// The EIP-2718 type byte of a frame transaction.
pub const TX_TYPE: u8 = FRAME_TX_TYPE;

const GAS_PER_BLOB: u64 = 131_072;
const MODE_PROOF: u64 = 3;
const ELIDED_FLAG: u64 = 0x40;
const PROOF_FLOOR_GAS_PER_BYTE: u64 = 48;
const PROTOCOL_VERIFIERS: [Address; 2] = [
    address!("00000000000000000000000000000000000081a1"),
    address!("00000000000000000000000000000000000081a3"),
];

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
    #[error("proof frame {index} has no valid claim in its {len} data bytes")]
    InvalidClaim { index: usize, len: usize },
    #[error("frame gas limits overflow")]
    GasOverflow,
    #[error("frame transaction has zero gas")]
    ZeroGas,
    #[error("frame transaction max fee is below the required fee")]
    MaxFeeBelowRequired,
}

/// A decoded frame transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameTransaction {
    pub chain_id: U256,
    /// The keyed nonce domains of the signature-list encoding, `None` when the encoding leaves the
    /// field out.
    pub nonce_keys: Option<Vec<U256>>,
    /// The sender's nonce, the sequence number under `nonce_keys` when they are present.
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
    let has_signatures = match (&nonce_keys, count) {
        (Some(keys), 7) if keys.is_empty() => false,
        (None, 7) | (Some(_), 8) => true,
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
        signature_hash(payload)?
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

/// The proof-frame encoding's hash: the first 32 bytes of `shake256(0x06 || payload)`, with
/// [`ELIDED_FLAG`] set on each PROOF frame and its data replaced by `claim || uint32be(len(proof))`.
fn signature_hash(payload: &[u8]) -> Result<B256, Error> {
    let field = rlp("frames");
    let mut fields = raw_items(payload).map_err(field)?;
    let frames_index = fields
        .len()
        .checked_sub(3)
        .ok_or(Error::FieldCount(fields.len()))?;
    let mut frames = raw_items(&fields[frames_index]).map_err(field)?;
    for (index, raw) in frames.iter_mut().enumerate() {
        let mut frame = Frame::decode(&mut &raw[..]).map_err(field)?;
        if frame.mode != MODE_PROOF || frame.flags & ELIDED_FLAG != 0 {
            continue;
        }
        let len = frame.data.len();
        let (claim, proof) = split_claim(&frame.data).ok_or(Error::InvalidClaim { index, len })?;
        let proof_len = u32::try_from(proof.len()).map_err(|_| Error::InvalidClaim { index, len })?;
        frame.data = [claim, &proof_len.to_be_bytes()].concat().into();
        frame.flags |= ELIDED_FLAG;
        *raw = encoded(&frame);
    }
    fields[frames_index] = list(&frames);
    let mut hasher = Shake256::default();
    hasher.update(&[TX_TYPE]);
    hasher.update(&list(&fields));
    let mut hash = B256::ZERO;
    hasher.finalize_xof().read(hash.as_mut_slice());
    Ok(hash)
}

/// Splits a PROOF frame's data into its claim, `k || m || key (k bytes) || msg (m bytes)`, and its
/// proof.
fn split_claim(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let (&[k, m], _) = data.split_first_chunk()?;
    if !(32..=64).contains(&k) || !(32..=64).contains(&m) {
        return None;
    }
    data.split_at_checked(2 + usize::from(k) + usize::from(m))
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
        let mut base = FRAME_TX_INTRINSIC_COST;
        let mut tokens = 0u64;
        let mut frame_floor = 0u64;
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
            let (priced_by_content, proof) = match split_claim(&frame.data) {
                Some(parts) if frame.mode == MODE_PROOF => parts,
                _ => (&frame.data[..], &[][..]),
            };
            let proof_bytes = proof.len() as u64;
            tokens += tokens_in_calldata(priced_by_content) + 4 * proof_bytes;
            let floor_per_byte = FRAME_TX_TOTAL_COST_FLOOR_PER_TOKEN * 4;
            let discount = if PROTOCOL_VERIFIERS.iter().any(|v| *frame.target == v.as_slice()) {
                floor_per_byte - PROOF_FLOOR_GAS_PER_BYTE
            } else {
                0
            };
            frame_floor += floor_per_byte * frame.length() as u64 - discount * proof_bytes;
        }
        let standard = (base + FRAME_TX_DATA_TOKEN_STANDARD_COST * tokens)
            .checked_add(frame_limits)
            .ok_or(Error::GasOverflow)?;
        let floor = (FRAME_TX_INTRINSIC_COST + frame_floor).wrapping_add(state);
        Ok(standard.max(floor))
    }

    /// The per-gas price the transaction pays at `base_fee` and `blob_base_fee`, the `GASPRICE`
    /// opcode value: `base_fee + min(max_priority_fee_per_gas * max_gas, max_fee - required) /
    /// max_gas`, where `required` is `max_gas * base_fee + blob_gas * blob_base_fee`.
    ///
    /// # Errors
    ///
    /// When [`Self::max_gas`] fails, its gas is zero, or its `max_fee` cannot cover `required`.
    pub fn gas_price(&self, base_fee: U256, blob_base_fee: U256) -> Result<U256, Error> {
        let gas = self.max_gas()?;
        if gas == 0 {
            return Err(Error::ZeroGas);
        }
        let gas = U256::from(gas);
        let budget = gas
            .checked_mul(base_fee)
            .and_then(|execution| {
                U256::from(self.blob_gas())
                    .checked_mul(blob_base_fee)
                    .and_then(|blobs| execution.checked_add(blobs))
            })
            .and_then(|required| self.fees.max_fee.checked_sub(required))
            .ok_or(Error::MaxFeeBelowRequired)?;
        let priority = self.fees.max_priority_fee_per_gas.saturating_mul(gas).min(budget);
        Ok(priority / gas + base_fee)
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
