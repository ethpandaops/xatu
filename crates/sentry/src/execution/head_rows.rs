use std::collections::HashSet;

use alloy_consensus::{
    Transaction as _, TxEnvelope, TxReceipt as _,
    proofs::{calculate_receipt_root, calculate_transaction_root},
};
use alloy_eips::Typed2718 as _;
use alloy_primitives::{Address, B256, Bytes, hex};
use alloy_rpc_types_eth::{Block, BlockTransactions, TransactionReceipt};
use anyhow::{Result, bail};
use xatu_proto::{
    Timestamp,
    wrappers::{boolv, sv, u32v, u64v},
    xatu::{
        ExecutionBlock, ExecutionHeadBlock, ExecutionHeadLogs, ExecutionHeadReceipts,
        ExecutionHeadTransaction, ExecutionLog, ExecutionReceipt, ExecutionSetCodeAuthorization,
        ExecutionTransaction, decorated_event::Data, event::Name,
    },
};

/// The largest encoded content event: well under the 10 MiB the internal Kafka path accepts.
pub(crate) const CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// A head block's rows, checked against its header.
pub(crate) struct HeadRows {
    pub(crate) block: ExecutionHeadBlock,
    pub(crate) transactions: Vec<ExecutionTransaction>,
    pub(crate) receipts: Vec<ExecutionReceipt>,
    pub(crate) logs: Vec<ExecutionLog>,
}

/// Builds a block's rows from `eth_getBlockByHash` with full transactions and, when the node
/// served them, `eth_getBlockReceipts`. Fails when the header does not hash to the block hash, or
/// when the transactions or receipts do not rebuild the roots the header commits to.
pub(crate) fn rows(block: &Block, receipts: Option<&[TransactionReceipt]>) -> Result<HeadRows> {
    let header = &block.header;
    let hash = header.hash;
    if header.inner.hash_slow() != hash {
        bail!("header of block {hash:#x} does not hash to it");
    }
    let BlockTransactions::Full(txs) = &block.transactions else {
        bail!("block {hash:#x} came without its transactions");
    };
    let envelopes: Vec<&TxEnvelope> = txs.iter().map(|t| t.inner.inner()).collect();
    if calculate_transaction_root(&envelopes) != header.inner.transactions_root {
        bail!("transactions of block {hash:#x} do not rebuild its transactions root");
    }
    let number = header.inner.number;
    let base_fee = header.inner.base_fee_per_gas;
    let transactions = txs
        .iter()
        .enumerate()
        .map(|(i, t)| transaction(number, i as u64, t.inner.signer(), t.inner.inner(), base_fee))
        .collect();

    let (receipts, logs) = match receipts {
        Some(receipts) => {
            check_receipts(hash, header.inner.receipts_root, &envelopes, receipts)?;
            let logs = receipts
                .iter()
                .flat_map(|r| {
                    r.inner
                        .logs()
                        .iter()
                        .enumerate()
                        .map(move |(i, l)| log(number, r, i as u32 + 1, l))
                })
                .collect::<Vec<_>>();
            (receipts.iter().map(|r| receipt(number, r)).collect(), Some(logs))
        }
        None => (Vec::new(), None),
    };

    Ok(HeadRows {
        block: ExecutionHeadBlock {
            block: Some(execution_block(block)),
            transaction_count: txs.len() as u32,
            log_count: logs
                .as_ref()
                .and_then(|l: &Vec<ExecutionLog>| u32v(l.len() as u32)),
        },
        transactions,
        receipts,
        logs: logs.unwrap_or_default(),
    })
}

fn check_receipts(
    hash: B256,
    receipts_root: B256,
    txs: &[&TxEnvelope],
    receipts: &[TransactionReceipt],
) -> Result<()> {
    if receipts.len() != txs.len() {
        bail!(
            "block {hash:#x} has {} transactions but {} receipts",
            txs.len(),
            receipts.len()
        );
    }
    for (tx, r) in txs.iter().zip(receipts) {
        if r.transaction_hash != *tx.tx_hash() || r.block_hash.is_some_and(|h| h != hash) {
            bail!(
                "receipt {:#x} does not belong to block {hash:#x}",
                r.transaction_hash
            );
        }
    }
    let envelopes: Vec<_> = receipts
        .iter()
        .map(|r| r.inner.clone().map_logs(|l| l.inner))
        .collect();
    if calculate_receipt_root(&envelopes) != receipts_root {
        bail!("receipts of block {hash:#x} do not rebuild its receipts root");
    }
    let mut indexes = HashSet::new();
    for l in receipts.iter().flat_map(|r| r.inner.logs()) {
        let Some(i) = l.log_index else {
            bail!("a log of block {hash:#x} has no log index");
        };
        if !indexes.insert(i) {
            bail!("block {hash:#x} has two logs with log index {i}");
        }
    }
    Ok(())
}

fn lower(a: &Address) -> String {
    format!("{a:#x}")
}

fn hash_hex(h: &B256) -> String {
    format!("{h:#x}")
}

fn bytes(b: &Bytes) -> String {
    hex::encode_prefixed(b)
}

fn u64_of(v: u128) -> Option<u64> {
    u64::try_from(v).ok()
}

fn execution_block(block: &Block) -> ExecutionBlock {
    let h = &block.header.inner;
    let extra = match bytes(&h.extra_data) {
        s if s == "0x" => String::new(),
        s => s,
    };
    let extra_string = if extra.is_empty() {
        Some(String::new())
    } else {
        String::from_utf8(h.extra_data.to_vec()).ok()
    };
    ExecutionBlock {
        block_number: h.number,
        block_hash: hash_hex(&block.header.hash),
        block_date_time: Some(Timestamp {
            seconds: i64::try_from(h.timestamp).unwrap_or(i64::MAX),
            nanos: 0,
        }),
        author: sv(lower(&h.beneficiary)),
        gas_used: u64v(h.gas_used),
        gas_limit: u64v(h.gas_limit),
        extra_data: sv(extra),
        extra_data_string: extra_string.and_then(sv),
        base_fee_per_gas: h.base_fee_per_gas.and_then(u64v),
        parent_hash: sv(hash_hex(&h.parent_hash)),
        state_root: sv(hash_hex(&h.state_root)),
        blob_gas_used: h.blob_gas_used.and_then(u64v),
        excess_blob_gas: h.excess_blob_gas.and_then(u64v),
        parent_beacon_block_root: h.parent_beacon_block_root.as_ref().map(hash_hex).and_then(sv),
        requests_hash: h.requests_hash.as_ref().map(hash_hex).and_then(sv),
        block_access_list_hash: h.block_access_list_hash.as_ref().map(hash_hex).and_then(sv),
        slot_number: h.slot_number.and_then(u64v),
        transactions_root: sv(hash_hex(&h.transactions_root)),
        receipts_root: sv(hash_hex(&h.receipts_root)),
        logs_bloom: sv(hex::encode_prefixed(h.logs_bloom)),
        mix_hash: sv(hash_hex(&h.mix_hash)),
        withdrawals_root: h.withdrawals_root.as_ref().map(hash_hex).and_then(sv),
        size: block.header.size.map(|s| s.saturating_to::<u64>()).and_then(u64v),
    }
}

#[expect(
    deprecated,
    reason = "the superseded fee fields are written as Cannon writes them, so head and canonical rows of one block agree"
)]
fn transaction(
    number: u64,
    index: u64,
    from: Address,
    tx: &TxEnvelope,
    base_fee: Option<u64>,
) -> ExecutionTransaction {
    let input = tx.input();
    let zeros = memchr::memchr_iter(0, input).count() as u32;
    let fee_market = tx.ty() >= 2;
    let access_list = tx.access_list().filter(|_| tx.ty() != 0);
    let max_fee = fee_market.then(|| u64_of(tx.max_fee_per_gas())).flatten();
    let max_priority = tx.max_priority_fee_per_gas().map(u64_of);
    ExecutionTransaction {
        block_number: number,
        transaction_index: index,
        transaction_hash: hash_hex(tx.tx_hash()),
        nonce: tx.nonce(),
        from_address: lower(&from),
        to_address: tx.to().map(|a| lower(&a)).and_then(sv),
        value: tx.value().to_string(),
        input: sv(bytes(input)),
        gas_limit: tx.gas_limit(),
        gas_price: if fee_market && (max_fee.is_none() || max_priority.flatten().is_none()) {
            0
        } else {
            u64_of(tx.effective_gas_price(base_fee)).unwrap_or(0)
        },
        transaction_type: u32::from(tx.ty()),
        max_priority_fee_per_gas: max_priority.flatten().unwrap_or(0),
        max_fee_per_gas: max_fee.unwrap_or(0),
        max_priority_fee_per_gas_value: max_priority.flatten().and_then(u64v),
        max_fee_per_gas_value: max_fee.and_then(u64v),
        n_input_bytes: input.len() as u32,
        n_input_zero_bytes: zeros,
        n_input_nonzero_bytes: input.len() as u32 - zeros,
        max_fee_per_blob_gas: tx.max_fee_per_blob_gas().and_then(u64_of).and_then(u64v),
        blob_versioned_hashes: tx
            .blob_versioned_hashes()
            .unwrap_or_default()
            .iter()
            .map(hash_hex)
            .collect(),
        authorization_list: tx
            .authorization_list()
            .unwrap_or_default()
            .iter()
            .map(|a| ExecutionSetCodeAuthorization {
                chain_id: a.chain_id().to_string(),
                address: lower(a.address()),
                nonce: a.nonce(),
                authority: a
                    .recover_authority()
                    .map_or_else(|_| String::new(), |x| lower(&x)),
            })
            .collect(),
        n_access_list_addresses: access_list.map(|l| l.0.len() as u32).and_then(u32v),
        access_list_addresses: access_list
            .map_or_else(Vec::new, |l| l.0.iter().map(|i| lower(&i.address)).collect()),
        access_list_storage_key_counts: access_list.map_or_else(Vec::new, |l| {
            l.0.iter().map(|i| i.storage_keys.len() as u32).collect()
        }),
        access_list_storage_keys: access_list.map_or_else(Vec::new, |l| {
            l.0.iter()
                .flat_map(|i| i.storage_keys.iter().map(hash_hex))
                .collect()
        }),
        ..Default::default()
    }
}

fn receipt(number: u64, r: &TransactionReceipt) -> ExecutionReceipt {
    let status = match r.inner.status_or_post_state() {
        alloy_consensus::Eip658Value::Eip658(ok) => boolv(ok),
        alloy_consensus::Eip658Value::PostState(_) => None,
    };
    ExecutionReceipt {
        block_number: number,
        transaction_index: r.transaction_index.unwrap_or_default(),
        transaction_hash: hash_hex(&r.transaction_hash),
        contract_address: r.contract_address.as_ref().map(lower).and_then(sv),
        cumulative_gas_used: r.inner.cumulative_gas_used(),
        gas_used: r.gas_used,
        effective_gas_price: u64_of(r.effective_gas_price).and_then(u64v),
        blob_gas_used: r.blob_gas_used.and_then(u64v),
        blob_gas_price: r.blob_gas_price.and_then(u64_of).and_then(u64v),
        logs_bloom: hex::encode_prefixed(r.inner.bloom()),
        status,
        transaction_type: u32::from(r.inner.tx_type() as u8),
    }
}

fn log(
    number: u64,
    r: &TransactionReceipt,
    internal_index: u32,
    l: &alloy_rpc_types_eth::Log,
) -> ExecutionLog {
    let topics = l.inner.data.topics();
    let topic = |i: usize| topics.get(i).map(hash_hex).and_then(sv);
    ExecutionLog {
        block_number: number,
        transaction_index: r.transaction_index.unwrap_or_default(),
        transaction_hash: hash_hex(&r.transaction_hash),
        internal_index,
        log_index: l.log_index.unwrap_or_default() as u32,
        address: lower(&l.inner.address),
        topic0: topics.first().map_or_else(|| "0x".to_string(), hash_hex),
        topic1: topic(1),
        topic2: topic(2),
        topic3: topic(3),
        data: sv(bytes(&l.inner.data.data)),
    }
}

fn chunks<T: prost::Message>(items: Vec<T>, budget: usize) -> Vec<Vec<T>> {
    let mut out = Vec::new();
    let mut current = Vec::new();
    let mut size = 0;
    for item in items {
        let len = item.encoded_len() + 8;
        if !current.is_empty() && size + len > budget {
            out.push(std::mem::take(&mut current));
            size = 0;
        }
        size += len;
        current.push(item);
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

impl HeadRows {
    /// The events that carry the rows: content in chunks of at most `budget` encoded bytes, then
    /// the block. Outputs deliver them independently, so a reader judges whether a block's content
    /// arrived from its `transaction_count` and `log_count`, not from the block row.
    pub(crate) fn events(self, budget: usize) -> Vec<(Name, Data)> {
        let Some(block) = self.block.block.as_ref() else {
            return Vec::new();
        };
        let (hash, number, time) = (
            block.block_hash.clone(),
            block.block_number,
            block.block_date_time,
        );
        let mut out = Vec::new();
        for transactions in chunks(self.transactions, budget) {
            out.push((
                Name::ExecutionHeadTransaction,
                Data::ExecutionHeadTransaction(ExecutionHeadTransaction {
                    block_hash: hash.clone(),
                    block_number: number,
                    block_date_time: time,
                    transactions,
                }),
            ));
        }
        for receipts in chunks(self.receipts, budget) {
            out.push((
                Name::ExecutionHeadReceipts,
                Data::ExecutionHeadReceipts(ExecutionHeadReceipts {
                    block_hash: hash.clone(),
                    block_number: number,
                    block_date_time: time,
                    receipts,
                }),
            ));
        }
        for logs in chunks(self.logs, budget) {
            out.push((
                Name::ExecutionHeadLogs,
                Data::ExecutionHeadLogs(ExecutionHeadLogs {
                    block_hash: hash.clone(),
                    block_number: number,
                    block_date_time: time,
                    logs,
                }),
            ));
        }
        out.push((Name::ExecutionHeadBlock, Data::ExecutionHeadBlock(self.block)));
        out
    }
}

#[cfg(test)]
mod tests;
