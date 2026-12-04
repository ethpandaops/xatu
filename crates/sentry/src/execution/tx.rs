use alloy_consensus::{
    EthereumTxEnvelope, Signed, Transaction as _, TxEip1559, TxEip2930, TxEip4844, TxEip7702, TxLegacy,
    Typed2718 as _, transaction::SignerRecoverable,
};
use alloy_eips::{
    eip2718::Encodable2718,
    eip2930::{AccessList, AccessListItem},
    eip7702::{Authorization, SignedAuthorization},
};
use alloy_primitives::{Address, B256, Bytes, Signature, TxKind, U256};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value};
use xatu_proto::{
    pbjson_types::{UInt32Value, UInt64Value},
    xatu::client_meta::AdditionalMempoolTransactionV2Data,
};

pub(crate) type Envelope = EthereumTxEnvelope<TxEip4844>;

const BLOB_GAS_PER_BLOB: u64 = 1 << 17;

fn secp256k1_n() -> U256 {
    U256::from_be_bytes(alloy_primitives::hex!(
        "fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141"
    ))
}

pub(crate) fn hex_number(s: &str, max_bits: usize) -> Result<U256> {
    if s.is_empty() {
        return Ok(U256::ZERO);
    }
    let digits = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .ok_or_else(|| anyhow!("hex string without 0x prefix"))?;
    if digits.is_empty() {
        bail!("hex string \"0x\"");
    }
    if digits.len() > 1 && digits.starts_with('0') {
        bail!("hex number with leading zero digits");
    }
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("invalid hex string");
    }
    if digits.len() > max_bits / 4 {
        if max_bits == 64 {
            bail!("hex number > 64 bits");
        }
        bail!("hex number > 256 bits");
    }
    U256::from_str_radix(digits, 16).map_err(|_| anyhow!("invalid hex string"))
}

pub(crate) fn decode_uint64(s: &str) -> Result<u64> {
    if s.is_empty() {
        bail!("empty hex string");
    }
    Ok(hex_number(s, 64)?.to::<u64>())
}

pub(crate) fn decode_big(s: &str) -> Result<U256> {
    if s.is_empty() {
        bail!("empty hex string");
    }
    hex_number(s, 256)
}

fn hex_bytes(s: &str, prefix: bool) -> Result<Vec<u8>> {
    if s.is_empty() {
        return Ok(Vec::new());
    }
    let digits = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(d) => d,
        None if prefix => bail!("hex string without 0x prefix"),
        None => s,
    };
    if digits.len() % 2 != 0 {
        bail!("hex string of odd length");
    }
    hex::decode(digits).map_err(|_| anyhow!("invalid hex string"))
}

fn string<'a>(v: &'a Value, ty: &str) -> Result<&'a str> {
    v.as_str()
        .ok_or_else(|| anyhow!("json: cannot unmarshal non-string into Go value of type {ty}"))
}

fn field<'a>(m: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    m.get(key).filter(|v| !v.is_null())
}

fn opt_u64(m: &Map<String, Value>, key: &str) -> Result<Option<u64>> {
    field(m, key)
        .map(|v| Ok(hex_number(string(v, "hexutil.Uint64")?, 64)?.to::<u64>()))
        .transpose()
}

fn opt_big(m: &Map<String, Value>, key: &str) -> Result<Option<U256>> {
    field(m, key)
        .map(|v| hex_number(string(v, "*hexutil.Big")?, 256))
        .transpose()
}

fn fixed<const N: usize>(v: &Value, ty: &str) -> Result<[u8; N]> {
    let raw = hex_bytes(string(v, ty)?, true)?;
    raw.try_into()
        .map_err(|raw: Vec<u8>| anyhow!("hex string has length {}, want {} for {ty}", raw.len() * 2, N * 2))
}

fn opt_address(m: &Map<String, Value>, key: &str) -> Result<Option<Address>> {
    field(m, key)
        .map(|v| fixed::<20>(v, "common.Address").map(Address::from))
        .transpose()
}

fn hashes(v: &Value) -> Result<Vec<B256>> {
    let list = v
        .as_array()
        .ok_or_else(|| anyhow!("json: cannot unmarshal non-array into Go value of type []common.Hash"))?;
    list.iter()
        .map(|h| fixed::<32>(h, "common.Hash").map(B256::from))
        .collect()
}

fn objects<'a>(v: &'a Value, ty: &str) -> Result<Vec<&'a Map<String, Value>>> {
    v.as_array()
        .ok_or_else(|| anyhow!("json: cannot unmarshal non-array into Go value of type {ty}"))?
        .iter()
        .map(|item| {
            item.as_object()
                .ok_or_else(|| anyhow!("json: cannot unmarshal non-object into Go value of type {ty}"))
        })
        .collect()
}

fn access_list(v: &Value) -> Result<AccessList> {
    let mut items = Vec::new();
    for tuple in objects(v, "types.AccessList")? {
        let address = opt_address(tuple, "address")?
            .ok_or_else(|| anyhow!("missing required field 'address' for AccessTuple"))?;
        let storage_keys = field(tuple, "storageKeys")
            .map(hashes)
            .transpose()?
            .ok_or_else(|| anyhow!("missing required field 'storageKeys' for AccessTuple"))?;
        items.push(AccessListItem {
            address,
            storage_keys,
        });
    }
    Ok(AccessList(items))
}

fn authorization_list(v: &Value) -> Result<Vec<SignedAuthorization>> {
    let mut out = Vec::new();
    for auth in objects(v, "types.SetCodeAuthorization")? {
        let required = |key: &str| anyhow!("missing required field '{key}' for SetCodeAuthorization");
        let chain_id = opt_big(auth, "chainId")?.ok_or_else(|| required("chainId"))?;
        let address = opt_address(auth, "address")?.ok_or_else(|| required("address"))?;
        let nonce = opt_u64(auth, "nonce")?.ok_or_else(|| required("nonce"))?;
        let y_parity = opt_u64(auth, "yParity")?.ok_or_else(|| required("yParity"))?;
        let r = opt_big(auth, "r")?.ok_or_else(|| required("r"))?;
        let s = opt_big(auth, "s")?.ok_or_else(|| required("s"))?;
        out.push(SignedAuthorization::new_unchecked(
            Authorization {
                chain_id,
                address,
                nonce,
            },
            y_parity as u8,
            r,
            s,
        ));
    }
    Ok(out)
}

struct TxJson {
    ty: u64,
    chain_id: Option<U256>,
    nonce: Option<u64>,
    to: Option<Address>,
    gas: Option<u64>,
    gas_price: Option<U256>,
    max_priority_fee_per_gas: Option<U256>,
    max_fee_per_gas: Option<U256>,
    max_fee_per_blob_gas: Option<U256>,
    value: Option<U256>,
    input: Option<Bytes>,
    access_list: Option<AccessList>,
    blob_versioned_hashes: Option<Vec<B256>>,
    authorization_list: Option<Vec<SignedAuthorization>>,
    v: Option<U256>,
    r: Option<U256>,
    s: Option<U256>,
    y_parity: Option<u64>,
}

impl TxJson {
    fn parse(m: &Map<String, Value>) -> Result<Self> {
        for (key, ty, len) in [
            ("blobs", "kzg4844.Blob", 131_072),
            ("commitments", "kzg4844.Commitment", 48),
            ("proofs", "kzg4844.Proof", 48),
        ] {
            if let Some(v) = field(m, key) {
                let list = v.as_array().ok_or_else(|| {
                    anyhow!("json: cannot unmarshal non-array into Go value of type []{ty}")
                })?;
                for item in list {
                    let raw = hex_bytes(string(item, ty)?, true)?;
                    if raw.len() != len {
                        bail!(
                            "hex string has length {}, want {} for {ty}",
                            raw.len() * 2,
                            len * 2
                        );
                    }
                }
            }
        }
        if let Some(h) = field(m, "hash") {
            fixed::<32>(h, "common.Hash")?;
        }
        Ok(Self {
            ty: opt_u64(m, "type")?.unwrap_or(0),
            chain_id: opt_big(m, "chainId")?,
            nonce: opt_u64(m, "nonce")?,
            to: opt_address(m, "to")?,
            gas: opt_u64(m, "gas")?,
            gas_price: opt_big(m, "gasPrice")?,
            max_priority_fee_per_gas: opt_big(m, "maxPriorityFeePerGas")?,
            max_fee_per_gas: opt_big(m, "maxFeePerGas")?,
            max_fee_per_blob_gas: opt_big(m, "maxFeePerBlobGas")?,
            value: opt_big(m, "value")?,
            input: field(m, "input")
                .map(|v| hex_bytes(string(v, "*hexutil.Bytes")?, true).map(Bytes::from))
                .transpose()?,
            access_list: field(m, "accessList").map(access_list).transpose()?,
            blob_versioned_hashes: field(m, "blobVersionedHashes").map(hashes).transpose()?,
            authorization_list: field(m, "authorizationList")
                .map(authorization_list)
                .transpose()?,
            v: opt_big(m, "v")?,
            r: opt_big(m, "r")?,
            s: opt_big(m, "s")?,
            y_parity: opt_u64(m, "yParity")?,
        })
    }

    fn y_parity_value(&self) -> Result<U256> {
        if let Some(y) = self.y_parity {
            if y > 1 {
                bail!("'yParity' field must be 0 or 1");
            }
            let y = U256::from(y);
            if self.v.is_some_and(|v| v != y) {
                bail!("'v' and 'yParity' fields do not match");
            }
            return Ok(y);
        }
        self.v
            .ok_or_else(|| anyhow!("missing required field 'v' or 'yParity' in transaction"))
    }
}

fn required<T>(v: Option<T>, what: &str) -> Result<T> {
    v.ok_or_else(|| anyhow!("missing required field '{what}"))
}

fn small<T: TryFrom<U256>>(v: U256, name: &str) -> Result<T> {
    T::try_from(v).map_err(|_| anyhow!("'{name}' value is too large"))
}

fn is_protected_v(v: U256) -> bool {
    v.bit_len() > 8 || !matches!(v.to::<u64>(), 0 | 1 | 27 | 28)
}

fn sanity_check_signature(v: U256, r: U256, s: U256, maybe_protected: bool) -> Result<bool> {
    let protected = is_protected_v(v);
    if protected && !maybe_protected {
        bail!("transaction type does not supported EIP-155 protected signatures");
    }
    let plain_v = if protected {
        if v < U256::from(35) || v.bit_len() > 64 {
            bail!("invalid transaction v, r, s values");
        }
        (v - U256::from(35)).bit(0)
    } else if maybe_protected {
        match v.to::<u64>() {
            27 => false,
            28 => true,
            _ => bail!("invalid transaction v, r, s values"),
        }
    } else {
        match v.to::<u64>() {
            0 => false,
            1 => true,
            _ => bail!("invalid transaction v, r, s values"),
        }
    };
    let n = secp256k1_n();
    if r < U256::from(1) || s < U256::from(1) || r >= n || s >= n {
        bail!("invalid transaction v, r, s values");
    }
    Ok(plain_v)
}

fn typed_signature(dec: &TxJson) -> Result<Signature> {
    let r = dec
        .r
        .ok_or_else(|| anyhow!("missing required field 'r' in transaction"))?;
    let s = dec
        .s
        .ok_or_else(|| anyhow!("missing required field 's' in transaction"))?;
    let v = dec.y_parity_value()?;
    if v.is_zero() && r.is_zero() && s.is_zero() {
        return Ok(Signature::new(r, s, false));
    }
    let parity = sanity_check_signature(v, r, s, false)?;
    Ok(Signature::new(r, s, parity))
}

pub(crate) fn decode(m: &Map<String, Value>) -> Result<Envelope> {
    let dec = TxJson::parse(m)?;
    let nonce = || required(dec.nonce, "nonce' in transaction");
    let value = || required(dec.value, "value' in transaction");
    let input = || required(dec.input.clone(), "input' in transaction");
    let access = || dec.access_list.clone().unwrap_or_default();
    let chain_id = || -> Result<u64> { small(required(dec.chain_id, "chainId' in transaction")?, "chainId") };
    let tip = || -> Result<u128> {
        small(
            required(dec.max_priority_fee_per_gas, "maxPriorityFeePerGas' for txdata")?,
            "maxPriorityFeePerGas",
        )
    };
    let fee_cap = || -> Result<u128> {
        small(
            required(dec.max_fee_per_gas, "maxFeePerGas' for txdata")?,
            "maxFeePerGas",
        )
    };
    let kind = |to: Option<Address>| to.map_or(TxKind::Create, TxKind::Call);
    Ok(match dec.ty {
        0 => {
            let nonce = nonce()?;
            let gas_limit = required(dec.gas, "gas' in transaction")?;
            let gas_price = small(required(dec.gas_price, "gasPrice' in transaction")?, "gasPrice")?;
            let value = value()?;
            let input = input()?;
            let r = required(dec.r, "r' in transaction")?;
            let s = required(dec.s, "s' in transaction")?;
            let v = required(dec.v, "v' in transaction")?;
            let (chain_id, parity) = if v.is_zero() && r.is_zero() && s.is_zero() {
                bail!("unsigned legacy transactions are not supported");
            } else {
                let parity = sanity_check_signature(v, r, s, true)?;
                if is_protected_v(v) {
                    (Some(((v - U256::from(35)) >> 1usize).to::<u64>()), parity)
                } else {
                    (None, parity)
                }
            };
            let tx = TxLegacy {
                chain_id,
                nonce,
                gas_price,
                gas_limit,
                to: kind(dec.to),
                value,
                input,
            };
            Envelope::Legacy(Signed::new_unhashed(tx, Signature::new(r, s, parity)))
        }
        1 => {
            let tx = TxEip2930 {
                chain_id: chain_id()?,
                nonce: nonce()?,
                gas_limit: required(dec.gas, "gas' in transaction")?,
                gas_price: small(required(dec.gas_price, "gasPrice' in transaction")?, "gasPrice")?,
                to: kind(dec.to),
                value: value()?,
                input: input()?,
                access_list: access(),
            };
            Envelope::Eip2930(Signed::new_unhashed(tx, typed_signature(&dec)?))
        }
        2 => {
            let tx = TxEip1559 {
                chain_id: chain_id()?,
                nonce: nonce()?,
                to: kind(dec.to),
                gas_limit: required(dec.gas, "gas' for txdata")?,
                max_priority_fee_per_gas: tip()?,
                max_fee_per_gas: fee_cap()?,
                value: value()?,
                input: input()?,
                access_list: access(),
            };
            Envelope::Eip1559(Signed::new_unhashed(tx, typed_signature(&dec)?))
        }
        3 => {
            let chain_id = chain_id()?;
            let nonce = nonce()?;
            let to = required(dec.to, "to' in transaction")?;
            let gas_limit = required(dec.gas, "gas' for txdata")?;
            let max_priority_fee_per_gas = tip()?;
            let max_fee_per_gas = fee_cap()?;
            let max_fee_per_blob_gas = small(
                required(dec.max_fee_per_blob_gas, "maxFeePerBlobGas' for txdata")?,
                "maxFeePerBlobGas",
            )?;
            let value = value()?;
            let input = input()?;
            let blob_versioned_hashes = required(
                dec.blob_versioned_hashes.clone(),
                "blobVersionedHashes' in transaction",
            )?;
            if blob_versioned_hashes.is_empty() {
                bail!("'blobVersionedHashes' must contain at least one hash");
            }
            let tx = TxEip4844 {
                chain_id,
                nonce,
                gas_limit,
                max_fee_per_gas,
                max_priority_fee_per_gas,
                to,
                value,
                access_list: access(),
                blob_versioned_hashes,
                max_fee_per_blob_gas,
                input,
            };
            Envelope::Eip4844(Signed::new_unhashed(tx, typed_signature(&dec)?))
        }
        4 => {
            let chain_id = chain_id()?;
            let nonce = nonce()?;
            let to = required(dec.to, "to' in transaction")?;
            let gas_limit = required(dec.gas, "gas' for txdata")?;
            let max_priority_fee_per_gas = tip()?;
            let max_fee_per_gas = fee_cap()?;
            let value = value()?;
            let input = input()?;
            let authorization_list = required(
                dec.authorization_list.clone(),
                "authorizationList' in transaction",
            )?;
            let tx = TxEip7702 {
                chain_id,
                nonce,
                gas_limit,
                max_fee_per_gas,
                max_priority_fee_per_gas,
                to,
                value,
                access_list: access(),
                authorization_list,
                input,
            };
            Envelope::Eip7702(Signed::new_unhashed(tx, typed_signature(&dec)?))
        }
        _ => bail!("transaction type not supported"),
    })
}

// Lenient: decodes hex digits up to the first invalid one and keeps the last 32 bytes, left-padded.
pub(crate) fn hex_to_hash(s: &str) -> B256 {
    let digits = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    let padded = if digits.len() % 2 == 1 {
        format!("0{digits}")
    } else {
        digits.to_string()
    };
    let mut bytes = Vec::with_capacity(padded.len() / 2);
    for pair in padded.as_bytes().chunks(2) {
        match std::str::from_utf8(pair)
            .ok()
            .and_then(|p| u8::from_str_radix(p, 16).ok())
        {
            Some(b) => bytes.push(b),
            None => break,
        }
    }
    let mut out = [0u8; 32];
    let take = bytes.len().min(32);
    out[32 - take..].copy_from_slice(&bytes[bytes.len() - take..]);
    B256::from(out)
}

pub(crate) fn parse_from_pool(m: &Map<String, Value>, reported: &str) -> Result<Envelope> {
    let tx = decode(m).map_err(|e| anyhow!("decoding transaction: {e}"))?;
    let expected = hex_to_hash(reported);
    if *tx.tx_hash() != expected {
        bail!(
            "decoded transaction hash {} differs from the reported {}",
            tx.tx_hash(),
            expected
        );
    }
    Ok(tx)
}

pub(crate) fn sender(tx: &Envelope, chain_id: u64) -> Result<Address> {
    let tx_chain = match tx {
        Envelope::Legacy(t) => t.tx().chain_id,
        Envelope::Eip7702(_) => bail!("transaction type not supported"),
        other => other.chain_id(),
    };
    if let Some(have) = tx_chain
        && have != chain_id
    {
        bail!("invalid chain id for signer: have {have} want {chain_id}");
    }
    tx.recover_signer()
        .map_err(|_| anyhow!("invalid transaction v, r, s values"))
}

pub(crate) fn raw(tx: &Envelope) -> Vec<u8> {
    tx.encoded_2718()
}

pub(crate) fn fees(tx: &Envelope) -> (u128, u128, u128) {
    match tx {
        Envelope::Legacy(t) => (t.tx().gas_price, t.tx().gas_price, t.tx().gas_price),
        Envelope::Eip2930(t) => (t.tx().gas_price, t.tx().gas_price, t.tx().gas_price),
        other => (
            other.max_fee_per_gas(),
            other.max_priority_fee_per_gas().unwrap_or_default(),
            other.max_fee_per_gas(),
        ),
    }
}

pub(crate) fn additional_data(
    tx: &Envelope,
    hash: &str,
    from: &str,
    chain_id: u64,
) -> (AdditionalMempoolTransactionV2Data, Option<anyhow::Error>) {
    let mut recovery_error = None;
    let from = if from.is_empty() {
        match sender(tx, chain_id) {
            Ok(a) => a.to_checksum(None),
            Err(e) => {
                recovery_error = Some(e);
                String::new()
            }
        }
    } else {
        from.to_string()
    };
    let hash = if hash.is_empty() {
        tx.tx_hash().to_string()
    } else {
        hash.to_string()
    };
    let (gas_price, tip, fee_cap) = fees(tx);
    let mut extra = AdditionalMempoolTransactionV2Data {
        hash,
        from,
        to: tx.to().map_or_default(|a| a.to_checksum(None)),
        nonce: Some(UInt64Value { value: tx.nonce() }),
        gas_price: gas_price.to_string(),
        gas: Some(UInt64Value {
            value: tx.gas_limit(),
        }),
        value: tx.value().to_string(),
        size: tx.encode_2718_len().to_string(),
        call_data_size: tx.input().len().to_string(),
        r#type: Some(UInt32Value {
            value: u32::from(tx.ty()),
        }),
        gas_tip_cap: tip.to_string(),
        gas_fee_cap: fee_cap.to_string(),
        ..Default::default()
    };
    if let Envelope::Eip4844(t) = tx {
        let t = t.tx();
        extra.blob_gas = Some(UInt64Value {
            value: BLOB_GAS_PER_BLOB * t.blob_versioned_hashes.len() as u64,
        });
        extra.blob_gas_fee_cap = t.max_fee_per_blob_gas.to_string();
        extra.blob_hashes = t.blob_versioned_hashes.iter().map(ToString::to_string).collect();
    }
    (extra, recovery_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_numbers_follow_hexutil() {
        assert_eq!(hex_number("0x0", 64).unwrap(), U256::ZERO);
        assert_eq!(hex_number("", 64).unwrap(), U256::ZERO);
        assert_eq!(hex_number("0x1F", 64).unwrap(), U256::from(31));
        assert!(hex_number("0x01", 64).is_err());
        assert!(hex_number("12", 64).is_err());
        assert!(hex_number("0x", 64).is_err());
        assert!(hex_number("0x10000000000000000", 64).is_err());
        assert!(decode_uint64("").is_err());
    }

    #[test]
    fn transactions_decode_and_describe() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("testdata/mempool_transactions.json")).unwrap();
        assert_eq!(cases.len(), 8);
        for case in cases {
            let input = case["input"].as_object().unwrap();
            let hash = input["hash"].as_str().unwrap();
            let tx = parse_from_pool(input, hash).unwrap();
            assert_eq!(
                xatu_common::bytes::hex0x(&raw(&tx)),
                case["raw"].as_str().unwrap()
            );
            let (extra, err) = additional_data(&tx, hash, input["from"].as_str().unwrap(), 1);
            assert!(err.is_none());
            assert_eq!(
                serde_json::to_value(&extra).unwrap(),
                case["additional_data"],
                "{hash}"
            );
            let (recovered, err) = additional_data(&tx, hash, "", 1);
            assert_eq!(recovered.from, case["recovered_from"].as_str().unwrap(), "{hash}");
            assert_eq!(err.is_some(), recovered.from.is_empty());
            assert!(parse_from_pool(input, "0x01").is_err());
        }
    }

    #[test]
    fn missing_fields_are_rejected() {
        let tx = serde_json::json!({"type": "0x2", "chainId": "0x1", "nonce": "0x1"});
        let err = decode(tx.as_object().unwrap()).unwrap_err();
        assert_eq!(err.to_string(), "missing required field 'gas' for txdata");
        let tx = serde_json::json!({"type": "0x5"});
        let err = decode(tx.as_object().unwrap()).unwrap_err();
        assert_eq!(err.to_string(), "transaction type not supported");
    }

    #[test]
    fn hex_to_hash_is_lenient() {
        assert_eq!(hex_to_hash("0x01"), B256::with_last_byte(1));
        assert_eq!(hex_to_hash("1"), B256::with_last_byte(1));
    }
}
