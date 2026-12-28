use alloy_primitives::{Address, B256, U256, hex, keccak256};
use alloy_rlp::Header;
use serde::Deserialize;
use xatu_frametx::{Error, Fees, Frame, Limits, TX_TYPE, decode};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Block {
    base_fee_per_gas: String,
    transactions: Vec<String>,
    frame_transactions: Vec<ElTransaction>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ElTransaction {
    transaction_index: String,
    hash: String,
    from: String,
    nonce: String,
    gas: String,
    gas_price: String,
    max_priority_fee_per_gas: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HashVector {
    name: String,
    raw_transaction: String,
    #[serde(default)]
    tx_hash: String,
    #[serde(default = "valid")]
    valid_transaction: bool,
}

fn valid() -> bool {
    true
}

fn bytes(s: &str) -> Vec<u8> {
    hex::decode(s).unwrap_or_else(|e| unreachable!("{s}: {e}"))
}

fn quantity(s: &str) -> U256 {
    U256::from_str_radix(s.trim_start_matches("0x"), 16).unwrap_or_else(|e| unreachable!("{s}: {e}"))
}

fn rlp_list(items: &[&[u8]]) -> Vec<u8> {
    let payload_length = items.iter().map(|i| i.len()).sum();
    let mut out = Vec::new();
    Header {
        list: true,
        payload_length,
    }
    .encode(&mut out);
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

fn split_list(item: &[u8]) -> Vec<Vec<u8>> {
    let mut buf = item;
    let mut payload = Header::decode_bytes(&mut buf, true).unwrap_or_else(|e| unreachable!("{e}"));
    let mut items = Vec::new();
    while !payload.is_empty() {
        let start = payload;
        let header = Header::decode(&mut payload).unwrap_or_else(|e| unreachable!("{e}"));
        payload = &payload[header.payload_length..];
        items.push(start[..start.len() - payload.len()].to_vec());
    }
    items
}

#[test]
fn signature_list_transactions_match_the_execution_client() {
    let block: Block = serde_json::from_str(include_str!("data/bogota-devnet-2-185501.json"))
        .unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(block.frame_transactions.len(), 17);
    let base_fee = quantity(&block.base_fee_per_gas);
    for want in &block.frame_transactions {
        let position = quantity(&want.transaction_index).to::<usize>();
        let raw = bytes(&block.transactions[position]);
        let tx = decode(&raw).unwrap_or_else(|e| unreachable!("transaction {position}: {e}"));
        assert_eq!(
            tx.hash,
            want.hash.parse::<B256>().unwrap_or_default(),
            "{position}"
        );
        assert_eq!(
            tx.sender,
            want.from.parse::<Address>().unwrap_or_default(),
            "{position}"
        );
        assert_eq!(U256::from(tx.nonce_seq), quantity(&want.nonce), "{position}");
        assert_eq!(
            tx.fees.max_priority_fee_per_gas,
            quantity(&want.max_priority_fee_per_gas)
        );
        assert_eq!(
            U256::from(tx.max_gas().unwrap_or_default()),
            quantity(&want.gas),
            "{position}"
        );
        assert_eq!(
            tx.gas_price(base_fee, U256::ZERO).ok(),
            Some(quantity(&want.gas_price)),
            "{position}"
        );
        assert_eq!(tx.size, raw.len() as u64);
        assert!(tx.signatures.is_some());
        assert!(tx.blobs.is_none());
    }
    let others = block.transactions.iter().filter(|t| !t.starts_with("0x06"));
    for raw in others {
        assert!(matches!(decode(&bytes(raw)), Err(Error::NotFrameTransaction)));
    }
}

#[test]
fn proof_frame_transactions_match_the_eip_hash_vectors() {
    let vectors: Vec<HashVector> =
        serde_json::from_str(include_str!("data/eip8141-transaction-hash-vectors.json"))
            .unwrap_or_else(|e| unreachable!("{e}"));
    let max_gas = [
        ("no-proofs", 123_050),
        ("empty-proof", 131_825),
        ("mixed", 140_676),
        ("replace-sighash-proof", 140_676),
        ("replace-explicit-proof", 140_676),
        ("variable-sighash", 131_941),
        ("variable-32-40", 132_741),
        ("variable-40-32", 132_741),
        ("wide-40", 132_229),
        ("literal-40", 132_241),
        ("literal-41", 132_233),
    ];
    let vectors = vectors.iter().filter(|v| v.valid_transaction).collect::<Vec<_>>();
    assert_eq!(vectors.len(), max_gas.len());
    for (vector, (name, gas)) in vectors.into_iter().zip(max_gas) {
        assert_eq!(vector.name, name);
        let raw = bytes(&vector.raw_transaction);
        let tx = decode(&raw).unwrap_or_else(|e| unreachable!("{name}: {e}"));
        assert_eq!(format!("{:#x}", tx.hash), vector.tx_hash, "{name}");
        assert_ne!(tx.hash, keccak256(&raw), "{name}");
        assert_eq!(tx.max_gas().ok(), Some(gas), "{name}");
        assert_eq!(tx.chain_id, U256::from(1), "{name}");
        assert_eq!(tx.nonce_seq, 7, "{name}");
        assert_eq!(tx.sender, Address::repeat_byte(0x11), "{name}");
        assert_eq!(tx.nonce_keys, Some(Vec::new()), "{name}");
        assert!(tx.signatures.is_none(), "{name}");
        assert_eq!(tx.size, raw.len() as u64, "{name}");
    }
}

#[test]
fn protocol_proofs_have_their_own_floor_price() {
    let vector: HashVector = serde_json::from_str(include_str!("data/eip8141-mixed-signatures.json"))
        .unwrap_or_else(|e| unreachable!("{e}"));
    let tx = decode(&bytes(&vector.raw_transaction)).unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(format!("{:#x}", tx.hash), vector.tx_hash);
    assert_eq!(tx.max_gas().ok(), Some(356_816));
}

#[test]
fn proof_frame_floor_prices_every_frame_byte() {
    let frame = Frame {
        mode: 0,
        flags: 0,
        target: alloy_primitives::Bytes::new(),
        limits: Limits {
            execution: 21_000,
            state: 0,
        },
        value: U256::ZERO,
        data: vec![0u8; 2000].into(),
    };
    let fees = Fees {
        max_fee: U256::from(10u64.pow(18)),
        max_priority_fee_per_gas: U256::from(10u64.pow(9)),
    };
    let payload = rlp_list(&[
        &alloy_rlp::encode(1u64),
        &rlp_list(&[]),
        &alloy_rlp::encode(7u64),
        &alloy_rlp::encode(Address::repeat_byte(0x11)),
        &alloy_rlp::encode(vec![frame]),
        &alloy_rlp::encode(fees),
        &rlp_list(&[]),
    ]);
    let mut raw = vec![TX_TYPE];
    raw.extend_from_slice(&payload);
    let tx = decode(&raw).unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(
        format!("{:#x}", tx.hash),
        "0xb0664dced4d01e3f9a50468eeec87b3702072abf18f1b155c4f47642c93bcc82"
    );
    assert_eq!(tx.max_gas().ok(), Some(140_960));
}

#[test]
fn blob_gas_is_paid_from_the_fee_budget_before_the_tip() {
    let vectors: Vec<HashVector> =
        serde_json::from_str(include_str!("data/eip8141-transaction-hash-vectors.json"))
            .unwrap_or_else(|e| unreachable!("{e}"));
    let mixed = vectors
        .iter()
        .find(|v| v.name == "mixed")
        .unwrap_or_else(|| unreachable!("mixed vector"));
    let tx = decode(&bytes(&mixed.raw_transaction)).unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(tx.blob_gas(), 131_072);
    let base_fee = U256::from(7);
    assert_eq!(
        tx.gas_price(base_fee, U256::from(1)).ok(),
        Some(U256::from(1_000_000_007u64))
    );
    assert_eq!(
        tx.gas_price(base_fee, U256::from(7_628_586_369_402u64)).ok(),
        Some(U256::from(752_988_354u64))
    );
    assert!(matches!(
        tx.gas_price(base_fee, U256::from(7_700_000_000_000u64)),
        Err(Error::MaxFeeBelowRequired)
    ));
}

#[test]
fn proof_frame_nonce_keys_must_be_empty() {
    let raw = "0x06f901c88501a5cdc305c2050903941111111111111111111111111111111111111111f90197f8c30308942222222222222222222222222222222222222222c4821f408080b8a4000000000000000000000000abababababababababababababababababababab5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c00000000000000000000000000000000000000000000000000000000000000000000000000000000f8870380942222222222222222222222222222222222222222c48223288080b868000000000000000000000000abababababababababababababababababababab000000000000000000000000000000000000000000000000000000000000000000070007000700070007000700070007000700070007000700070007000700070007000700070007ce010380c4824e2080808400010203f8380280943333333333333333333333333333333333333333c6827530821388880de0b6b3a76400009000000000000000000000ffffffffffffcd87038d7ea4c680008477359400c0";
    assert!(matches!(decode(&bytes(raw)), Err(Error::FieldCount(7))));
}

#[test]
fn signature_list_assert_frame_is_priced_as_data() {
    let assert_frame = bytes(
        "0x06f9014801c007941111111111111111111111111111111111111111f8a0f87f0380943333333333333333333333333333333333333333c48275308080b8605a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0000000000000000000000000000000000000000000000000000000000000000de0280943333333333333333333333333333333333333333c4827530808080f87cf87a01941111111111111111111111111111111111111111a02222222222222222222222222222222222222222222222222222222222222222b8414444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444ce880de0b6b3a7640000843b9aca00c0",
    );
    let default_frame = bytes(
        "0x06f9014801c007941111111111111111111111111111111111111111f8a0f87f8080943333333333333333333333333333333333333333c48275308080b8605a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0000000000000000000000000000000000000000000000000000000000000000de0280943333333333333333333333333333333333333333c4827530808080f87cf87a01941111111111111111111111111111111111111111a02222222222222222222222222222222222222222222222222222222222222222b8414444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444ce880de0b6b3a7640000843b9aca00c0",
    );
    let tx = decode(&assert_frame).unwrap_or_else(|e| unreachable!("{e}"));
    let twin = decode(&default_frame).unwrap_or_else(|e| unreachable!("{e}"));
    assert!(tx.signatures.is_some());
    assert_eq!(tx.frames[0].mode, 3);
    assert_eq!(tx.hash, keccak256(&assert_frame));
    assert!(tx.max_gas().is_ok());
    assert_eq!(tx.max_gas().ok(), twin.max_gas().ok());
}

#[test]
fn network_wrapper_carries_blobs_without_changing_hash_or_size() {
    let raw = bytes(
        "0x06f8e18501a5cdc305c08301717f9487f4e342fa4a02ba22d2cceaf889e74897d464cef866ca010380c4821388808080de02049420a518a530f6c882288b7eb134d5a67a02e7908cc4827530808080dc02049420a518a530f6c882288b7eb134d5a67a02e7908cc201808080de02809420a518a530f6c882288b7eb134d5a67a02e7908cc4827530808080f848f846018080b84101257063ab5e3dc0bbbb13cd3a82121e324232051af202968a1686a0e5f4b028eb32623a330d787d0a9160a7a26a98c2b968960036daa5040278014fd03edd0ef3cd8705e28155b2e8008477359400c0",
    );
    let plain = decode(&raw).unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(plain.size, 228);

    let mut blob = vec![0u8; 131_072];
    blob[0] = 1;
    let blobs = rlp_list(&[&alloy_rlp::encode(&blob[..])]);
    let commitments = rlp_list(&[&alloy_rlp::encode(&[0xc0u8; 48][..])]);
    let wrapper = rlp_list(&[
        &raw[1..],
        &alloy_rlp::encode(1u64),
        &blobs,
        &commitments,
        &rlp_list(&[]),
    ]);
    let mut wrapped = vec![TX_TYPE];
    wrapped.extend_from_slice(&wrapper);

    let tx = decode(&wrapped).unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(tx.hash, plain.hash);
    assert_eq!(tx.size, plain.size);
    assert_eq!(tx.blobs.as_ref().map(|b| b[0].len()), Some(131_072));

    wrapped.push(0);
    assert!(matches!(decode(&wrapped), Err(Error::TrailingBytes)));
}

#[test]
fn nonce_keys_are_optional() {
    let raw = bytes(
        "0x06f8ca8429d103d8c02f94e2ed134a13367e23c4343cea3e031431e4fecb41f89cf86b048080c4820bb88080b86000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000000f4c752bdf5bb3172d8eae93675997970281a673eb3f0fe90b5a23dac69753f84ca010380c482c350808080e30280940146c89fbc8642d78d470e553f21befb3ea1d81ac482c35080850332839b5c80c0cd870ae35d630768008477359400c0",
    );
    let keyed = decode(&raw).unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(
        format!("{:#x}", keyed.hash),
        "0x0ecdddc0fbb1996a06fa616e5bd51a4031b156a5aa15837ae33261d2485e306d"
    );
    assert_eq!(keyed.nonce_keys, Some(Vec::new()));

    let fields = split_list(&raw[1..]);
    let without_keys: Vec<&[u8]> = fields
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 1)
        .map(|(_, f)| &f[..])
        .collect();
    let payload = rlp_list(&without_keys);
    let mut plain = vec![TX_TYPE];
    plain.extend_from_slice(&payload);

    let tx = decode(&plain).unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(tx.nonce_keys, None);
    assert_eq!(tx.nonce_seq, keyed.nonce_seq);
    assert_eq!(tx.sender, keyed.sender);
    assert_eq!(tx.frames, keyed.frames);
    assert_eq!(tx.signatures, keyed.signatures);
    assert_eq!(tx.fees, keyed.fees);
    assert_eq!(tx.hash, keccak256(&plain));
}

#[test]
fn rejects_what_is_not_a_frame_transaction() {
    assert!(matches!(decode(&[]), Err(Error::NotFrameTransaction)));
    assert!(matches!(decode(&[0x7f, 0xc0]), Err(Error::NotFrameTransaction)));
    assert!(decode(&[TX_TYPE, 0xc0]).is_err());
    assert!(decode(&[TX_TYPE, 0x80]).is_err());
}
