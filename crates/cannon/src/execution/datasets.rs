use std::{collections::HashMap, fs::File, path::PathBuf};

use anyhow::{Context, Result, bail};
use arrow::{
    array::{
        Array, ArrayRef, AsArray, BooleanArray, LargeStringArray, RecordBatch, StringArray, StringViewArray,
        UInt64Array,
    },
    compute::cast,
    datatypes::{DataType, UInt64Type},
};
use parquet::arrow::{ProjectionMask, arrow_reader::ParquetRecordBatchReaderBuilder};
use xatu_proto::xatu::{self as x, CannonType, decorated_event::Data as D, event::Name};

use crate::{
    config::{ExecutionDeriverConfig, ExecutionDeriversConfig},
    util::{strv, u64v},
};

pub(crate) struct Dataset {
    pub(crate) cannon_type: CannonType,
    pub(crate) event_name: Name,
    pub(crate) config: fn(&ExecutionDeriversConfig) -> &ExecutionDeriverConfig,
    pub(crate) cryo_name: &'static str,
    pub(crate) module: &'static str,
    pub(crate) label: &'static str,
    pub(crate) collect_label: &'static str,
    pub(crate) columns: &'static [&'static str],
    fields: &'static [(&'static str, Kind)],
    stamps_internal_index: bool,
    payload: fn(&[Row<'_>], &[u32]) -> D,
}

#[derive(Clone, Copy)]
enum Kind {
    Str,
    Int,
    Bool,
}

use Kind::{Bool, Int, Str};

pub(crate) static ALL: [Dataset; 16] = [
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalBlock,
        event_name: Name::ExecutionCanonicalBlock,
        config: |c| &c.block,
        cryo_name: "blocks",
        module: "cannon/event/execution/block",
        label: "block",
        collect_label: "blocks",
        columns: &[
            "block_number",
            "block_hash",
            "author",
            "gas_used",
            "gas_limit",
            "extra_data",
            "timestamp",
            "base_fee_per_gas",
            "parent_hash",
            "state_root",
            "blob_gas_used",
            "excess_blob_gas",
        ],
        fields: &[
            ("block_number", Int),
            ("block_hash", Str),
            ("author", Str),
            ("gas_used", Int),
            ("gas_limit", Int),
            ("extra_data", Str),
            ("timestamp", Int),
            ("base_fee_per_gas", Int),
            ("parent_hash", Str),
            ("state_root", Str),
            ("blob_gas_used", Int),
            ("excess_blob_gas", Int),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalBlock(x::ExecutionCanonicalBlock {
                blocks: map_rows(rows, index, block),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalTransaction,
        event_name: Name::ExecutionCanonicalTransaction,
        config: |c| &c.transaction,
        cryo_name: "transactions",
        module: "cannon/event/execution/transaction",
        label: "transaction",
        collect_label: "transactions",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "nonce",
            "from_address",
            "to_address",
            "value",
            "input",
            "gas_limit",
            "gas_used",
            "gas_price",
            "transaction_type",
            "max_priority_fee_per_gas",
            "max_fee_per_gas",
            "success",
            "n_input_bytes",
            "n_input_zero_bytes",
            "n_input_nonzero_bytes",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("nonce", Int),
            ("from_address", Str),
            ("to_address", Str),
            ("value_string", Str),
            ("input", Str),
            ("gas_limit", Int),
            ("gas_used", Int),
            ("gas_price", Int),
            ("transaction_type", Int),
            ("max_priority_fee_per_gas", Int),
            ("max_fee_per_gas", Int),
            ("success", Bool),
            ("n_input_bytes", Int),
            ("n_input_zero_bytes", Int),
            ("n_input_nonzero_bytes", Int),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalTransaction(x::ExecutionCanonicalTransaction {
                transactions: map_rows(rows, index, transaction),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalLogs,
        event_name: Name::ExecutionCanonicalLogs,
        config: |c| &c.logs,
        cryo_name: "logs",
        module: "cannon/event/execution/logs",
        label: "logs",
        collect_label: "logs",
        columns: &[
            "block_number",
            "transaction_index",
            "log_index",
            "transaction_hash",
            "address",
            "topic0",
            "topic1",
            "topic2",
            "topic3",
            "data",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("log_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("topic0", Str),
            ("topic1", Str),
            ("topic2", Str),
            ("topic3", Str),
            ("data", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalLogs(x::ExecutionCanonicalLogs {
                logs: map_rows(rows, index, log),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalTraces,
        event_name: Name::ExecutionCanonicalTraces,
        config: |c| &c.traces,
        cryo_name: "traces",
        module: "cannon/event/execution/traces",
        label: "traces",
        collect_label: "traces",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "action_from",
            "action_to",
            "action_value",
            "action_gas",
            "action_input",
            "action_call_type",
            "action_init",
            "action_reward_type",
            "action_type",
            "result_gas_used",
            "result_output",
            "result_code",
            "result_address",
            "trace_address",
            "subtraces",
            "error",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("action_from", Str),
            ("action_to", Str),
            ("action_value", Str),
            ("action_gas", Int),
            ("action_input", Str),
            ("action_call_type", Str),
            ("action_init", Str),
            ("action_reward_type", Str),
            ("action_type", Str),
            ("result_gas_used", Int),
            ("result_output", Str),
            ("result_code", Str),
            ("result_address", Str),
            ("trace_address", Str),
            ("subtraces", Int),
            ("error", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalTraces(x::ExecutionCanonicalTraces {
                traces: map_rows(rows, index, trace),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalNativeTransfers,
        event_name: Name::ExecutionCanonicalNativeTransfers,
        config: |c| &c.native_transfers,
        cryo_name: "native_transfers",
        module: "cannon/event/execution/native_transfers",
        label: "native transfers",
        collect_label: "native transfers",
        columns: &[
            "block_number",
            "transaction_index",
            "transfer_index",
            "transaction_hash",
            "from_address",
            "to_address",
            "value",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transfer_index", Int),
            ("transaction_hash", Str),
            ("from_address", Str),
            ("to_address", Str),
            ("value_string", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalNativeTransfers(x::ExecutionCanonicalNativeTransfers {
                native_transfers: map_rows(rows, index, |r, i| x::ExecutionNativeTransfer {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    transfer_index: r.u("transfer_index"),
                    from_address: r.s("from_address"),
                    to_address: r.s("to_address"),
                    value: r.s("value_string"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalErc20Transfers,
        event_name: Name::ExecutionCanonicalErc20Transfers,
        config: |c| &c.erc20_transfers,
        cryo_name: "erc20_transfers",
        module: "cannon/event/execution/erc20_transfers",
        label: "erc20_transfers",
        collect_label: "erc20_transfers",
        columns: &[
            "block_number",
            "transaction_index",
            "log_index",
            "transaction_hash",
            "erc20",
            "from_address",
            "to_address",
            "value",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("log_index", Int),
            ("transaction_hash", Str),
            ("erc20", Str),
            ("from_address", Str),
            ("to_address", Str),
            ("value_string", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalErc20Transfers(x::ExecutionCanonicalErc20Transfers {
                erc20_transfers: map_rows(rows, index, |r, i| x::ExecutionErc20Transfer {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    log_index: r.u("log_index"),
                    erc20: r.s("erc20"),
                    from_address: r.s("from_address"),
                    to_address: r.s("to_address"),
                    value: r.s("value_string"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalErc721Transfers,
        event_name: Name::ExecutionCanonicalErc721Transfers,
        config: |c| &c.erc721_transfers,
        cryo_name: "erc721_transfers",
        module: "cannon/event/execution/erc721_transfers",
        label: "erc721 transfers",
        collect_label: "erc721 transfers",
        columns: &[
            "block_number",
            "transaction_index",
            "log_index",
            "transaction_hash",
            "erc20",
            "from_address",
            "to_address",
            "token_id",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("log_index", Int),
            ("transaction_hash", Str),
            ("erc20", Str),
            ("from_address", Str),
            ("to_address", Str),
            ("token_id_string", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalErc721Transfers(x::ExecutionCanonicalErc721Transfers {
                erc721_transfers: map_rows(rows, index, |r, i| x::ExecutionErc721Transfer {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    log_index: r.u("log_index"),
                    erc721: r.s("erc20"),
                    from_address: r.s("from_address"),
                    to_address: r.s("to_address"),
                    token: r.s("token_id_string"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalContracts,
        event_name: Name::ExecutionCanonicalContracts,
        config: |c| &c.contracts,
        cryo_name: "contracts",
        module: "cannon/event/execution/contracts",
        label: "contracts",
        collect_label: "contracts",
        columns: &[
            "block_number",
            "create_index",
            "transaction_hash",
            "contract_address",
            "deployer",
            "factory",
            "init_code",
            "code",
            "init_code_hash",
            "n_init_code_bytes",
            "n_code_bytes",
            "code_hash",
        ],
        fields: &[
            ("block_number", Int),
            ("create_index", Int),
            ("transaction_hash", Str),
            ("contract_address", Str),
            ("deployer", Str),
            ("factory", Str),
            ("init_code", Str),
            ("code", Str),
            ("init_code_hash", Str),
            ("n_init_code_bytes", Int),
            ("n_code_bytes", Int),
            ("code_hash", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalContracts(x::ExecutionCanonicalContracts {
                contracts: map_rows(rows, index, |r, i| x::ExecutionContract {
                    block_number: r.u("block_number"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    create_index: r.u32("create_index"),
                    contract_address: r.s("contract_address"),
                    deployer: r.s("deployer"),
                    factory: r.s("factory"),
                    init_code: r.s("init_code"),
                    code: r.opt_s("code"),
                    init_code_hash: r.s("init_code_hash"),
                    n_init_code_bytes: r.u32("n_init_code_bytes"),
                    n_code_bytes: r.u32("n_code_bytes"),
                    code_hash: r.s("code_hash"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalBalanceDiffs,
        event_name: Name::ExecutionCanonicalBalanceDiffs,
        config: |c| &c.balance_diffs,
        cryo_name: "balance_diffs",
        module: "cannon/event/execution/balance_diffs",
        label: "balance diffs",
        collect_label: "balance diffs",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "address",
            "from_value",
            "to_value",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("from_value_string", Str),
            ("to_value_string", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalBalanceDiffs(x::ExecutionCanonicalBalanceDiffs {
                balance_diffs: map_rows(rows, index, |r, i| x::ExecutionBalanceDiff {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    address: r.s("address"),
                    from_value: r.s("from_value_string"),
                    to_value: r.s("to_value_string"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalStorageDiffs,
        event_name: Name::ExecutionCanonicalStorageDiffs,
        config: |c| &c.storage_diffs,
        cryo_name: "storage_diffs",
        module: "cannon/event/execution/storage_diffs",
        label: "storage diffs",
        collect_label: "storage diffs",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "address",
            "slot",
            "from_value",
            "to_value",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("slot", Str),
            ("from_value", Str),
            ("to_value", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalStorageDiffs(x::ExecutionCanonicalStorageDiffs {
                storage_diffs: map_rows(rows, index, |r, i| x::ExecutionStorageDiff {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    address: r.s("address"),
                    slot: r.s("slot"),
                    from_value: r.s("from_value"),
                    to_value: r.s("to_value"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalNonceDiffs,
        event_name: Name::ExecutionCanonicalNonceDiffs,
        config: |c| &c.nonce_diffs,
        cryo_name: "nonce_diffs",
        module: "cannon/event/execution/nonce_diffs",
        label: "nonce_diffs",
        collect_label: "nonce_diffs",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "address",
            "from_value",
            "to_value",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("from_value", Int),
            ("to_value", Int),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalNonceDiffs(x::ExecutionCanonicalNonceDiffs {
                nonce_diffs: map_rows(rows, index, |r, i| x::ExecutionNonceDiff {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    address: r.s("address"),
                    from_value: r.u("from_value"),
                    to_value: r.u("to_value"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalBalanceReads,
        event_name: Name::ExecutionCanonicalBalanceReads,
        config: |c| &c.balance_reads,
        cryo_name: "balance_reads",
        module: "cannon/event/execution/balance_reads",
        label: "balance reads",
        collect_label: "balance reads",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "address",
            "balance",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("balance_string", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalBalanceReads(x::ExecutionCanonicalBalanceReads {
                balance_reads: map_rows(rows, index, |r, i| x::ExecutionBalanceRead {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    address: r.s("address"),
                    balance: r.s("balance_string"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalStorageReads,
        event_name: Name::ExecutionCanonicalStorageReads,
        config: |c| &c.storage_reads,
        cryo_name: "storage_reads",
        module: "cannon/event/execution/storage_reads",
        label: "storage reads",
        collect_label: "storage reads",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "contract_address",
            "slot",
            "value",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("contract_address", Str),
            ("slot", Str),
            ("value", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalStorageReads(x::ExecutionCanonicalStorageReads {
                storage_reads: map_rows(rows, index, |r, i| x::ExecutionStorageRead {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    contract_address: r.s("contract_address"),
                    slot: r.s("slot"),
                    value: r.s("value"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalNonceReads,
        event_name: Name::ExecutionCanonicalNonceReads,
        config: |c| &c.nonce_reads,
        cryo_name: "nonce_reads",
        module: "cannon/event/execution/nonce_reads",
        label: "nonce reads",
        collect_label: "nonce reads",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "address",
            "nonce",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("nonce", Int),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalNonceReads(x::ExecutionCanonicalNonceReads {
                nonce_reads: map_rows(rows, index, |r, i| x::ExecutionNonceRead {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    address: r.s("address"),
                    nonce: r.u("nonce"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalFourByteCounts,
        event_name: Name::ExecutionCanonicalFourByteCounts,
        config: |c| &c.four_byte_counts,
        cryo_name: "four_byte_counts",
        module: "cannon/event/execution/four_byte_counts",
        label: "four_byte_counts",
        collect_label: "four_byte_counts",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "signature",
            "size",
            "count",
        ],
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("signature", Str),
            ("size", Int),
            ("count", Int),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalFourByteCounts(x::ExecutionCanonicalFourByteCounts {
                four_byte_counts: map_rows(rows, index, |r, _| x::ExecutionFourByteCount {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    signature: r.s("signature"),
                    size: r.u("size"),
                    count: r.u("count"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalAddressAppearances,
        event_name: Name::ExecutionCanonicalAddressAppearances,
        config: |c| &c.address_appearances,
        cryo_name: "address_appearances",
        module: "cannon/event/execution/address_appearances",
        label: "address appearances",
        collect_label: "address appearances",
        columns: &["block_number", "transaction_hash", "address", "relationship"],
        fields: &[
            ("block_number", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("relationship", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalAddressAppearances(x::ExecutionCanonicalAddressAppearances {
                address_appearances: map_rows(rows, index, |r, i| x::ExecutionAddressAppearance {
                    block_number: r.u("block_number"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    address: r.s("address"),
                    relationship: r.s("relationship"),
                }),
            })
        },
    },
];

impl Dataset {
    pub(crate) fn read(&self, files: &[PathBuf]) -> Result<Rows> {
        let mut batches = Vec::new();
        for file in files {
            batches.extend(
                read_file(file, self.fields)
                    .with_context(|| format!("failed to read parquet {}", file.display()))?,
            );
        }
        Ok(Rows { batches })
    }

    pub(crate) fn payloads(&self, rows: &Rows, size: usize) -> Vec<D> {
        let all: Vec<Row<'_>> = rows.iter().collect();
        let index = if self.stamps_internal_index {
            internal_index(&all)
        } else {
            vec![0; all.len()]
        };
        all.chunks(size)
            .zip(index.chunks(size))
            .map(|(rows, index)| (self.payload)(rows, index))
            .collect()
    }
}

fn map_rows<T>(rows: &[Row<'_>], index: &[u32], f: fn(&Row<'_>, u32) -> T) -> Vec<T> {
    rows.iter().zip(index).map(|(r, i)| f(r, *i)).collect()
}

fn block(r: &Row<'_>, _: u32) -> x::ExecutionBlock {
    let extra = match r.s("extra_data") {
        s if s == "0x" => String::new(),
        s => s,
    };
    let extra_string = if extra.is_empty() {
        Some(String::new())
    } else {
        decode_hex_utf8(&extra)
    };
    x::ExecutionBlock {
        block_number: r.u("block_number"),
        block_hash: r.s("block_hash"),
        block_date_time: Some(xatu_proto::Timestamp {
            seconds: r.u("timestamp") as i64,
            nanos: 0,
        }),
        author: r.opt_s("author"),
        gas_used: u64v(r.u("gas_used")),
        gas_limit: u64v(r.u("gas_limit")),
        extra_data: strv(extra),
        extra_data_string: extra_string.and_then(strv),
        base_fee_per_gas: u64v(r.u("base_fee_per_gas")),
        parent_hash: r.opt_s("parent_hash"),
        state_root: r.opt_s("state_root"),
        blob_gas_used: r.opt_u("blob_gas_used").and_then(u64v),
        excess_blob_gas: r.opt_u("excess_blob_gas").and_then(u64v),
    }
}

fn decode_hex_utf8(s: &str) -> Option<String> {
    let raw = alloy_primitives::hex::decode(s).ok()?;
    String::from_utf8(raw).ok()
}

fn transaction(r: &Row<'_>, _: u32) -> x::ExecutionTransaction {
    x::ExecutionTransaction {
        block_number: r.u("block_number"),
        transaction_index: r.u("transaction_index"),
        transaction_hash: r.s("transaction_hash"),
        nonce: r.u("nonce"),
        from_address: r.s("from_address"),
        to_address: r.opt_s("to_address"),
        value: r.s("value_string"),
        input: r.opt_s("input"),
        gas_limit: r.u("gas_limit"),
        gas_used: r.u("gas_used"),
        gas_price: r.u("gas_price"),
        transaction_type: r.u32("transaction_type"),
        max_priority_fee_per_gas: r.u("max_priority_fee_per_gas"),
        max_fee_per_gas: r.u("max_fee_per_gas"),
        success: r.b("success"),
        n_input_bytes: r.u32("n_input_bytes"),
        n_input_zero_bytes: r.u32("n_input_zero_bytes"),
        n_input_nonzero_bytes: r.u32("n_input_nonzero_bytes"),
    }
}

fn log(r: &Row<'_>, i: u32) -> x::ExecutionLog {
    let topic0 = match r.s("topic0") {
        s if s.is_empty() => "0x".to_string(),
        s => s,
    };
    x::ExecutionLog {
        block_number: r.u("block_number"),
        transaction_index: r.u("transaction_index"),
        transaction_hash: r.s("transaction_hash"),
        internal_index: i,
        log_index: r.u32("log_index"),
        address: r.s("address"),
        topic0,
        topic1: r.opt_s("topic1"),
        topic2: r.opt_s("topic2"),
        topic3: r.opt_s("topic3"),
        data: r.opt_s("data"),
    }
}

fn trace(r: &Row<'_>, i: u32) -> x::ExecutionTrace {
    x::ExecutionTrace {
        block_number: r.u("block_number"),
        transaction_index: r.u("transaction_index"),
        transaction_hash: r.s("transaction_hash"),
        internal_index: i,
        action_from: r.s("action_from"),
        action_to: r.opt_s("action_to"),
        action_value: r.s("action_value"),
        action_gas: r.u("action_gas"),
        action_input: r.opt_s("action_input"),
        action_call_type: r.s("action_call_type"),
        action_init: r.opt_s("action_init"),
        action_reward_type: r.s("action_reward_type"),
        action_type: r.s("action_type"),
        result_gas_used: r.u("result_gas_used"),
        result_output: r.opt_s("result_output"),
        result_code: r.opt_s("result_code"),
        result_address: r.opt_s("result_address"),
        trace_address: r.opt_s("trace_address"),
        subtraces: r.u32("subtraces"),
        error: r.opt_s("error"),
    }
}

fn internal_index(rows: &[Row<'_>]) -> Vec<u32> {
    let mut seen: HashMap<(u64, &str), u32> = HashMap::with_capacity(rows.len());
    rows.iter()
        .map(|r| {
            let n = seen
                .entry((r.u("block_number"), r.str_ref("transaction_hash")))
                .or_insert(0);
            *n += 1;
            *n
        })
        .collect()
}

enum Col {
    Str(StringArray),
    LargeStr(LargeStringArray),
    StrView(StringViewArray),
    Int(UInt64Array),
    Bool(BooleanArray),
    Missing,
}

struct Batch {
    len: usize,
    cols: HashMap<&'static str, Col>,
}

pub(crate) struct Rows {
    batches: Vec<Batch>,
}

impl Rows {
    fn iter(&self) -> impl Iterator<Item = Row<'_>> {
        self.batches
            .iter()
            .flat_map(|batch| (0..batch.len).map(move |i| Row { batch, i }))
    }
}

#[derive(Clone, Copy)]
struct Row<'a> {
    batch: &'a Batch,
    i: usize,
}

impl<'a> Row<'a> {
    fn col(&self, name: &str) -> &'a Col {
        self.batch.cols.get(name).unwrap_or(&Col::Missing)
    }

    fn str_ref(&self, name: &str) -> &'a str {
        match self.col(name) {
            Col::Str(a) if a.is_valid(self.i) => a.value(self.i),
            Col::LargeStr(a) if a.is_valid(self.i) => a.value(self.i),
            Col::StrView(a) if a.is_valid(self.i) => a.value(self.i),
            _ => "",
        }
    }

    fn s(&self, name: &str) -> String {
        self.str_ref(name).to_string()
    }

    fn opt_s(&self, name: &str) -> Option<xatu_proto::pbjson_types::StringValue> {
        match self.str_ref(name) {
            "" => None,
            s => strv(s.to_string()),
        }
    }

    fn opt_u(&self, name: &str) -> Option<u64> {
        match self.col(name) {
            Col::Int(a) if a.is_valid(self.i) => Some(a.value(self.i)),
            _ => None,
        }
    }

    fn u(&self, name: &str) -> u64 {
        self.opt_u(name).unwrap_or(0)
    }

    fn u32(&self, name: &str) -> u32 {
        self.u(name) as u32
    }

    fn b(&self, name: &str) -> bool {
        match self.col(name) {
            Col::Bool(a) => a.is_valid(self.i) && a.value(self.i),
            _ => false,
        }
    }
}

fn read_file(path: &PathBuf, fields: &'static [(&'static str, Kind)]) -> Result<Vec<Batch>> {
    let builder = ParquetRecordBatchReaderBuilder::try_new(File::open(path)?)?;
    let schema = builder.schema().clone();
    let roots: Vec<usize> = fields
        .iter()
        .filter_map(|(name, _)| schema.index_of(name).ok())
        .collect();
    let mask = ProjectionMask::roots(builder.parquet_schema(), roots);
    let reader = builder.with_projection(mask).build()?;
    let mut out = Vec::new();
    for batch in reader {
        out.push(convert(&batch?, fields)?);
    }
    Ok(out)
}

fn convert(batch: &RecordBatch, fields: &'static [(&'static str, Kind)]) -> Result<Batch> {
    let mut cols = HashMap::with_capacity(fields.len());
    for (name, kind) in fields {
        let Some(array) = batch.column_by_name(name) else {
            cols.insert(*name, Col::Missing);
            continue;
        };
        cols.insert(*name, column(name, array, *kind)?);
    }
    Ok(Batch {
        len: batch.num_rows(),
        cols,
    })
}

fn column(name: &str, array: &ArrayRef, kind: Kind) -> Result<Col> {
    let dt = array.data_type();
    let col = match kind {
        Str if *dt == DataType::Utf8 => Col::Str(array.as_string::<i32>().clone()),
        Str if *dt == DataType::LargeUtf8 => Col::LargeStr(array.as_string::<i64>().clone()),
        Str if *dt == DataType::Utf8View => Col::StrView(array.as_string_view().clone()),
        Int if dt.is_integer() => Col::Int(
            cast(array, &DataType::UInt64)?
                .as_primitive::<UInt64Type>()
                .clone(),
        ),
        Bool if *dt == DataType::Boolean => Col::Bool(array.as_boolean().clone()),
        _ => bail!("column {name} has unexpected type {dt}"),
    };
    Ok(col)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use arrow::{
        array::{BooleanArray, LargeStringArray, UInt32Array, UInt64Array},
        datatypes::{Field, Schema},
    };
    use parquet::arrow::ArrowWriter;

    use super::*;

    fn write(dir: &std::path::Path, name: &str, columns: Vec<(&str, ArrayRef)>) -> PathBuf {
        let schema = Arc::new(Schema::new(
            columns
                .iter()
                .map(|(n, a)| Field::new(*n, a.data_type().clone(), true))
                .collect::<Vec<_>>(),
        ));
        let batch =
            RecordBatch::try_new(Arc::clone(&schema), columns.into_iter().map(|(_, a)| a).collect()).unwrap();
        let path = dir.join(name);
        let mut writer = ArrowWriter::try_new(File::create(&path).unwrap(), schema, None).unwrap();
        writer.write(&batch).unwrap();
        writer.close().unwrap();
        path
    }

    fn strs(v: &[Option<&str>]) -> ArrayRef {
        Arc::new(LargeStringArray::from(v.to_vec()))
    }

    fn dataset(cryo_name: &str) -> &'static Dataset {
        ALL.iter().find(|d| d.cryo_name == cryo_name).unwrap()
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xatu-el-datasets-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn blocks_map_to_events() {
        let dir = temp_dir();
        let file = write(
            &dir,
            "blocks.parquet",
            vec![
                (
                    "block_number",
                    Arc::new(UInt32Array::from(vec![Some(7), Some(8), None])),
                ),
                ("block_hash", strs(&[Some("0xaa"), Some("0xbb"), Some("0xcc")])),
                ("author", strs(&[Some("0x01"), None, Some("0x03")])),
                ("gas_used", Arc::new(UInt64Array::from(vec![1, 2, 3]))),
                ("extra_data", strs(&[Some("0x"), Some("0x6869"), Some("0xff00")])),
                (
                    "timestamp",
                    Arc::new(UInt32Array::from(vec![1_700_000_000, 0, 5])),
                ),
                (
                    "base_fee_per_gas",
                    Arc::new(UInt64Array::from(vec![Some(9), None, None])),
                ),
                (
                    "blob_gas_used",
                    Arc::new(UInt64Array::from(vec![Some(0), None, Some(4)])),
                ),
            ],
        );
        let rows = dataset("blocks").read(&[file]).unwrap();
        let payloads = dataset("blocks").payloads(&rows, 2);
        std::fs::remove_dir_all(&dir).unwrap();
        let blocks: Vec<x::ExecutionBlock> = payloads
            .into_iter()
            .flat_map(|p| match p {
                D::ExecutionCanonicalBlock(b) => b.blocks,
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(blocks.len(), 3);
        let b = &blocks[0];
        assert_eq!((b.block_number, b.block_hash.as_str()), (7, "0xaa"));
        assert_eq!(b.block_date_time.map(|t| t.seconds), Some(1_700_000_000));
        assert_eq!(b.extra_data.as_ref().map(|v| v.value.as_str()), Some(""));
        assert_eq!(b.extra_data_string.as_ref().map(|v| v.value.as_str()), Some(""));
        assert_eq!(b.base_fee_per_gas.map(|v| v.value), Some(9));
        assert_eq!(b.gas_limit.map(|v| v.value), Some(0));
        assert_eq!(b.blob_gas_used.map(|v| v.value), Some(0));
        assert!(b.excess_blob_gas.is_none() && b.parent_hash.is_none());
        let b = &blocks[1];
        assert!(b.author.is_none() && b.blob_gas_used.is_none());
        assert_eq!(b.base_fee_per_gas.map(|v| v.value), Some(0));
        assert_eq!(b.extra_data_string.as_ref().map(|v| v.value.as_str()), Some("hi"));
        let b = &blocks[2];
        assert_eq!(b.block_number, 0);
        assert_eq!(b.extra_data.as_ref().map(|v| v.value.as_str()), Some("0xff00"));
        assert!(b.extra_data_string.is_none());
    }

    #[test]
    fn logs_stamp_internal_index_per_block_and_transaction() {
        let dir = temp_dir();
        let a = write(
            &dir,
            "a.parquet",
            vec![
                ("block_number", Arc::new(UInt32Array::from(vec![5, 5, 5]))),
                ("transaction_hash", strs(&[Some("0x1"), Some("0x1"), Some("0x2")])),
                ("log_index", Arc::new(UInt32Array::from(vec![0, 1, 2]))),
                ("topic0", strs(&[None, Some("0xdd"), Some("0xdd")])),
                ("topic1", strs(&[None, Some("0x11"), None])),
                ("data", strs(&[Some("0x"), Some("0x00"), None])),
            ],
        );
        let b = write(
            &dir,
            "b.parquet",
            vec![
                ("block_number", Arc::new(UInt32Array::from(vec![5, 6]))),
                ("transaction_hash", strs(&[Some("0x1"), Some("0x1")])),
            ],
        );
        let rows = dataset("logs").read(&[a, b]).unwrap();
        let payloads = dataset("logs").payloads(&rows, 100);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(payloads.len(), 1);
        let Some(D::ExecutionCanonicalLogs(logs)) = payloads.into_iter().next() else {
            unreachable!("logs payload");
        };
        let index: Vec<u32> = logs.logs.iter().map(|l| l.internal_index).collect();
        assert_eq!(index, vec![1, 2, 1, 3, 1]);
        assert_eq!(logs.logs[0].topic0, "0x");
        assert_eq!(logs.logs[0].data.as_ref().map(|v| v.value.as_str()), Some("0x"));
        assert!(logs.logs[0].topic1.is_none() && logs.logs[2].data.is_none());
        assert_eq!(
            logs.logs[1].topic1.as_ref().map(|v| v.value.as_str()),
            Some("0x11")
        );
    }

    #[test]
    fn transactions_chunk_and_read_bools() {
        let dir = temp_dir();
        let file = write(
            &dir,
            "tx.parquet",
            vec![
                ("block_number", Arc::new(UInt32Array::from(vec![1, 1, 2]))),
                ("transaction_index", Arc::new(UInt64Array::from(vec![0, 1, 0]))),
                ("to_address", strs(&[None, Some("0xto"), Some("0xto")])),
                (
                    "value_string",
                    strs(&[Some("1000000000000000000000"), Some("0"), None]),
                ),
                (
                    "success",
                    Arc::new(BooleanArray::from(vec![Some(true), Some(false), None])),
                ),
                ("transaction_type", Arc::new(UInt32Array::from(vec![2, 0, 3]))),
            ],
        );
        let rows = dataset("transactions").read(&[file]).unwrap();
        let payloads = dataset("transactions").payloads(&rows, 2);
        std::fs::remove_dir_all(&dir).unwrap();
        let txs: Vec<Vec<x::ExecutionTransaction>> = payloads
            .into_iter()
            .map(|p| match p {
                D::ExecutionCanonicalTransaction(t) => t.transactions,
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(txs.iter().map(Vec::len).collect::<Vec<_>>(), vec![2, 1]);
        assert!(txs[0][0].to_address.is_none() && txs[0][0].success);
        assert_eq!(txs[0][0].value, "1000000000000000000000");
        assert!(!txs[0][1].success && !txs[1][0].success);
        assert_eq!((txs[1][0].transaction_type, txs[1][0].value.as_str()), (3, ""));
    }

    #[test]
    fn rejects_columns_of_the_wrong_type() {
        let dir = temp_dir();
        let file = write(&dir, "bad.parquet", vec![("block_number", strs(&[Some("1")]))]);
        let err = dataset("blocks").read(&[file]).err().map(|e| format!("{e:#}"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            err.unwrap_or_default()
                .ends_with("column block_number has unexpected type LargeUtf8")
        );
    }
}
