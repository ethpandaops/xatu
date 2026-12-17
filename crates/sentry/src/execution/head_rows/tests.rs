use std::{collections::HashSet, io::Read as _};

use alloy_rpc_types_eth::{Block, BlockTransactions, TransactionReceipt};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use xatu_proto::pbjson_types::{StringValue, UInt32Value, UInt64Value};

use super::*;

struct Fixture {
    block: Block,
    receipts: Vec<TransactionReceipt>,
    cannon: Value,
    counts: Value,
}

fn fixture() -> Fixture {
    let mut raw = String::new();
    flate2::read::GzDecoder::new(&include_bytes!("../testdata/head_block_26631768.json.gz")[..])
        .read_to_string(&mut raw)
        .unwrap();
    let v: Value = serde_json::from_str(&raw).unwrap();
    Fixture {
        block: serde_json::from_value(v["block"].clone()).unwrap(),
        receipts: serde_json::from_value(v["receipts"].clone()).unwrap(),
        cannon: v["cannon"].clone(),
        counts: v["counts"].clone(),
    }
}

fn hex_null(v: Option<&StringValue>) -> Value {
    v.map(|s| s.value.as_str())
        .filter(|s| *s != "0x")
        .map_or(Value::Null, |s| json!(s))
}

fn nonempty(v: Option<&StringValue>) -> Value {
    v.map(|s| s.value.as_str())
        .filter(|s| !s.is_empty())
        .map_or(Value::Null, |s| json!(s))
}

fn n64(v: Option<&UInt64Value>) -> Value {
    v.map_or(Value::Null, |v| json!(v.value.to_string()))
}

fn n32(v: Option<&UInt32Value>) -> Value {
    v.map_or(Value::Null, |v| json!(v.value.to_string()))
}

fn sha(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

fn block_columns(b: &ExecutionBlock) -> Value {
    json!({
        "block_number": b.block_number.to_string(),
        "block_hash": b.block_hash,
        "block_date_time": b.block_date_time.unwrap().seconds.to_string(),
        "author": hex_null(b.author.as_ref()),
        "gas_used": n64(b.gas_used.as_ref()),
        "gas_limit": n64(b.gas_limit.as_ref()),
        "extra_data": hex_null(b.extra_data.as_ref()),
        "extra_data_string": hex_null(b.extra_data_string.as_ref()),
        "base_fee_per_gas": n64(b.base_fee_per_gas.as_ref()),
        "parent_hash": nonempty(b.parent_hash.as_ref()),
        "state_root": nonempty(b.state_root.as_ref()),
        "blob_gas_used": n64(b.blob_gas_used.as_ref()),
        "excess_blob_gas": n64(b.excess_blob_gas.as_ref()),
        "parent_beacon_block_root": nonempty(b.parent_beacon_block_root.as_ref()),
        "requests_hash": nonempty(b.requests_hash.as_ref()),
        "block_access_list_hash": nonempty(b.block_access_list_hash.as_ref()),
        "slot_number": n64(b.slot_number.as_ref()),
        "transactions_root": nonempty(b.transactions_root.as_ref()),
        "receipts_root": nonempty(b.receipts_root.as_ref()),
        "logs_bloom": nonempty(b.logs_bloom.as_ref()),
        "mix_hash": nonempty(b.mix_hash.as_ref()),
        "withdrawals_root": nonempty(b.withdrawals_root.as_ref()),
        "size": n64(b.size.as_ref()),
    })
}

#[expect(deprecated, reason = "Cannon still writes the superseded fee columns")]
fn transaction_columns(t: &ExecutionTransaction) -> Value {
    let input = hex_null(t.input.as_ref());
    json!({
        "transaction_index": t.transaction_index.to_string(),
        "transaction_hash": t.transaction_hash,
        "nonce": t.nonce.to_string(),
        "from_address": t.from_address,
        "to_address": hex_null(t.to_address.as_ref()),
        "value": t.value,
        "gas_limit": t.gas_limit.to_string(),
        "gas_price": t.gas_price.to_string(),
        "transaction_type": t.transaction_type.to_string(),
        "max_priority_fee_per_gas": t.max_priority_fee_per_gas.to_string(),
        "max_fee_per_gas": t.max_fee_per_gas.to_string(),
        "n_input_bytes": t.n_input_bytes.to_string(),
        "n_input_zero_bytes": t.n_input_zero_bytes.to_string(),
        "n_input_nonzero_bytes": t.n_input_nonzero_bytes.to_string(),
        "max_priority_fee_per_gas_value": n64(t.max_priority_fee_per_gas_value.as_ref()),
        "max_fee_per_gas_value": n64(t.max_fee_per_gas_value.as_ref()),
        "max_fee_per_blob_gas": n64(t.max_fee_per_blob_gas.as_ref()),
        "blob_versioned_hashes": t.blob_versioned_hashes,
        "authorization_chain_ids": t.authorization_list.iter().map(|a| a.chain_id.clone()).collect::<Vec<_>>(),
        "authorization_addresses": t.authorization_list.iter().map(|a| a.address.clone()).collect::<Vec<_>>(),
        "authorization_nonces": t.authorization_list.iter().map(|a| a.nonce.to_string()).collect::<Vec<_>>(),
        "authorization_authorities": t.authorization_list.iter().map(|a| a.authority.clone()).collect::<Vec<_>>(),
        "n_access_list_addresses": n32(t.n_access_list_addresses.as_ref()),
        "access_list_addresses": t.access_list_addresses,
        "access_list_storage_key_counts": t.access_list_storage_key_counts.iter().map(u32::to_string).collect::<Vec<_>>(),
        "access_list_storage_keys": t.access_list_storage_keys,
        "input_sha256": sha(input.as_str().unwrap_or_default()),
        "input_null": input.is_null(),
    })
}

fn receipt_columns(r: &ExecutionReceipt) -> Value {
    json!({
        "transaction_index": r.transaction_index.to_string(),
        "transaction_hash": r.transaction_hash,
        "contract_address": nonempty(r.contract_address.as_ref()),
        "cumulative_gas_used": r.cumulative_gas_used.to_string(),
        "gas_used": r.gas_used.to_string(),
        "effective_gas_price": n64(r.effective_gas_price.as_ref()),
        "blob_gas_used": n64(r.blob_gas_used.as_ref()),
        "blob_gas_price": n64(r.blob_gas_price.as_ref()),
        "logs_bloom": r.logs_bloom,
        "status": r.status.as_ref().map_or(Value::Null, |s| json!(s.value.to_string())),
        "transaction_type": r.transaction_type.to_string(),
    })
}

fn log_columns(l: &ExecutionLog) -> Value {
    let data = hex_null(l.data.as_ref());
    json!({
        "transaction_index": l.transaction_index.to_string(),
        "transaction_hash": l.transaction_hash,
        "internal_index": l.internal_index.to_string(),
        "log_index": l.log_index.to_string(),
        "address": l.address,
        "topic0": l.topic0,
        "topic1": hex_null(l.topic1.as_ref()),
        "topic2": hex_null(l.topic2.as_ref()),
        "topic3": hex_null(l.topic3.as_ref()),
        "data_sha256": sha(data.as_str().unwrap_or_default()),
        "data_null": data.is_null(),
    })
}

fn assert_columns(what: &str, got: &Value, want: &Map<String, Value>) {
    for (column, value) in want {
        assert_eq!(got.get(column), Some(value), "{what}: {column}");
    }
}

#[test]
fn rows_built_from_rpc_match_the_rows_cannon_wrote_for_the_same_block() {
    let f = fixture();
    let rows = rows(&f.block, Some(&f.receipts)).unwrap();

    assert_eq!(
        rows.transactions.len(),
        f.counts["transactions"].as_u64().unwrap() as usize
    );
    assert_eq!(
        rows.receipts.len(),
        f.counts["receipts"].as_u64().unwrap() as usize
    );
    assert_eq!(rows.logs.len(), f.counts["logs"].as_u64().unwrap() as usize);
    assert_eq!(rows.block.transaction_count as usize, rows.transactions.len());
    assert_eq!(
        rows.block.log_count.map(|c| c.value as usize),
        Some(rows.logs.len())
    );

    let block = rows.block.block.as_ref().unwrap();
    assert_columns(
        "block",
        &block_columns(block),
        f.cannon["block"].as_object().unwrap(),
    );
    for want in f.cannon["transactions"].as_array().unwrap() {
        let i: usize = want["transaction_index"].as_str().unwrap().parse().unwrap();
        let got = transaction_columns(&rows.transactions[i]);
        assert_columns(&format!("transaction {i}"), &got, want.as_object().unwrap());
    }
    for want in f.cannon["receipts"].as_array().unwrap() {
        let i: usize = want["transaction_index"].as_str().unwrap().parse().unwrap();
        let got = receipt_columns(&rows.receipts[i]);
        assert_columns(&format!("receipt {i}"), &got, want.as_object().unwrap());
    }
    for want in f.cannon["logs"].as_array().unwrap() {
        let i: u32 = want["log_index"].as_str().unwrap().parse().unwrap();
        let got = rows.logs.iter().find(|l| l.log_index == i).unwrap();
        assert_columns(&format!("log {i}"), &log_columns(got), want.as_object().unwrap());
    }
}

#[test]
fn log_indexes_are_unique_within_the_block() {
    let f = fixture();
    let rows = rows(&f.block, Some(&f.receipts)).unwrap();
    let unique: HashSet<u32> = rows.logs.iter().map(|l| l.log_index).collect();
    assert_eq!(unique.len(), rows.logs.len());

    let mut receipts = f.receipts.clone();
    let first = receipts
        .iter()
        .flat_map(|r| r.inner.logs())
        .next()
        .and_then(|l| l.log_index);
    let second = receipts.iter_mut().find(|r| r.inner.logs().len() > 1).unwrap();
    let alloy_consensus::ReceiptEnvelope::Eip1559(with_bloom) = &mut second.inner else {
        unreachable!("the fixture's first receipt with two logs is a type 2 one");
    };
    with_bloom.receipt.logs[1].log_index = first;
    let err = rows_for(&f.block, Some(&receipts));
    assert!(err.contains("two logs with log index"), "{err}");
}

fn rows_for(block: &Block, receipts: Option<&[TransactionReceipt]>) -> String {
    match rows(block, receipts) {
        Ok(_) => String::new(),
        Err(e) => e.to_string(),
    }
}

#[test]
fn a_block_without_receipts_keeps_its_transactions_and_has_no_log_count() {
    let f = fixture();
    let rows = rows(&f.block, None).unwrap();
    assert_eq!(rows.transactions.len(), 76);
    assert!(rows.receipts.is_empty() && rows.logs.is_empty());
    assert_eq!(rows.block.transaction_count, 76);
    assert_eq!(rows.block.log_count, None);
}

#[test]
fn content_that_does_not_match_the_header_is_rejected() {
    let f = fixture();

    let mut dropped = f.block.clone();
    if let BlockTransactions::Full(txs) = &mut dropped.transactions {
        txs.pop();
    }
    assert!(rows_for(&dropped, None).contains("transactions root"));

    let mut renamed = f.block.clone();
    renamed.header.inner.gas_used += 1;
    assert!(rows_for(&renamed, None).contains("does not hash"));

    let short = &f.receipts[..f.receipts.len() - 1];
    assert!(rows_for(&f.block, Some(short)).contains("receipts"));
}

#[test]
fn events_carry_every_row_in_chunks_under_the_budget_with_the_block_last() {
    let f = fixture();
    let rows = rows(&f.block, Some(&f.receipts)).unwrap();
    let events = rows.events(16 * 1024);

    let (last, _) = events.last().unwrap();
    assert_eq!(*last, Name::ExecutionHeadBlock);
    let (mut txs, mut receipts, mut logs) = (0, 0, 0);
    let mut chunks = 0;
    for (_, data) in &events {
        match data {
            Data::ExecutionHeadTransaction(c) => {
                chunks += 1;
                txs += c.transactions.len();
                assert_eq!(c.block_number, 26_631_768);
                assert_eq!(
                    c.block_hash,
                    "0x4e1aa52f9900d30dbebeda32d2773570949ea9c8835b6acf46acd2b8162d1d2d"
                );
            }
            Data::ExecutionHeadReceipts(c) => receipts += c.receipts.len(),
            Data::ExecutionHeadLogs(c) => logs += c.logs.len(),
            _ => {}
        }
    }
    assert_eq!((txs, receipts, logs), (76, 76, 70));
    assert!(chunks > 1, "76 transactions should not fit one 16 KiB chunk");

    let single = rows_for_events(&f, CHUNK_BYTES);
    assert_eq!(single, 4, "one event per kind at the default budget");
}

fn rows_for_events(f: &Fixture, budget: usize) -> usize {
    rows(&f.block, Some(&f.receipts)).unwrap().events(budget).len()
}
