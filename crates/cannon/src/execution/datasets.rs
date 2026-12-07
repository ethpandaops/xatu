use std::collections::HashMap;

use anyhow::Result;
use xatu_proto::xatu::{self as x, CannonType, decorated_event::Data as D, event::Name};

use crate::{
    config::{ExecutionDeriverConfig, ExecutionDeriversConfig},
    util::{boolv, strv, u32v, u64v},
};

use super::{
    cryo::Frame,
    rows::{self, Kind, Row, Rows},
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
    pub(crate) collect: Collect,
    pub(super) fields: &'static [(&'static str, Kind)],
    stamps_internal_index: bool,
    payload: fn(&[Row<'_>], &[u32]) -> D,
    /// What the rows have to satisfy before they are mapped, for a dataset whose columns can
    /// disagree with each other. `None` is nothing to check.
    check: Option<fn(&Rows<'_>) -> Result<()>>,
}

/// How a dataset is collected. A block access list dataset is one of several that cryo fills from
/// the same `eth_getBlockAccessList`, so they are collected together.
#[derive(Clone, Copy)]
pub(crate) enum Collect {
    Scalar,
    BlockAccessList,
}

use Kind::{Bool, Int, Str};

pub(crate) static ALL: [Dataset; 26] = [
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
            "parent_beacon_block_root",
            "requests_hash",
            "block_access_list_hash",
            "slot_number",
            "uncles_hash",
            "transactions_root",
            "receipts_root",
            "logs_bloom",
            "mix_hash",
            "nonce",
            "withdrawals_root",
            "size",
            "difficulty",
            "total_difficulty",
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
            ("parent_beacon_block_root", Str),
            ("requests_hash", Str),
            ("block_access_list_hash", Str),
            ("slot_number", Int),
            ("uncles_hash", Str),
            ("transactions_root", Str),
            ("receipts_root", Str),
            ("logs_bloom", Str),
            ("mix_hash", Str),
            ("nonce", Str),
            ("withdrawals_root", Str),
            ("size", Int),
            ("difficulty", Int),
            ("total_difficulty_string", Str),
        ],
        collect: Collect::Scalar,
        check: None,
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
            "max_fee_per_blob_gas",
            "blob_versioned_hashes",
            "n_authorizations",
            "authorization_chain_ids",
            "authorization_addresses",
            "authorization_nonces",
            "authorization_authorities",
            "n_access_list_addresses",
            "access_list_addresses",
            "access_list_storage_key_counts",
            "access_list_storage_keys",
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
            ("max_fee_per_blob_gas", Int),
            ("blob_versioned_hashes", Str),
            ("n_authorizations", Int),
            ("authorization_chain_ids", Str),
            ("authorization_addresses", Str),
            ("authorization_nonces", Str),
            ("authorization_authorities", Str),
            ("n_access_list_addresses", Int),
            ("access_list_addresses", Str),
            ("access_list_storage_key_counts", Str),
            ("access_list_storage_keys", Str),
        ],
        collect: Collect::Scalar,
        check: Some(transaction_lists),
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        cannon_type: CannonType::ExecutionCanonicalReceipts,
        event_name: Name::ExecutionCanonicalReceipts,
        config: |c| &c.receipts,
        cryo_name: "receipts",
        module: "cannon/event/execution/receipts",
        label: "receipts",
        collect_label: "receipts",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "contract_address",
            "cumulative_gas_used",
            "gas_used",
            "effective_gas_price",
            "blob_gas_used",
            "blob_gas_price",
            "logs_bloom",
            "status",
            "transaction_type",
        ],
        collect: Collect::Scalar,
        check: None,
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("contract_address", Str),
            ("cumulative_gas_used", Int),
            ("gas_used", Int),
            ("effective_gas_price", Int),
            ("blob_gas_used", Int),
            ("blob_gas_price", Int),
            ("logs_bloom", Str),
            ("status", Bool),
            ("transaction_type", Int),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalReceipts(x::ExecutionCanonicalReceipts {
                receipts: map_rows(rows, index, |r, _| x::ExecutionReceipt {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    contract_address: r.opt_s("contract_address"),
                    cumulative_gas_used: r.u("cumulative_gas_used"),
                    gas_used: r.u("gas_used"),
                    effective_gas_price: r.opt_u("effective_gas_price").and_then(u64v),
                    blob_gas_used: r.opt_u("blob_gas_used").and_then(u64v),
                    blob_gas_price: r.opt_u("blob_gas_price").and_then(u64v),
                    logs_bloom: r.s("logs_bloom"),
                    status: r.opt_b("status").and_then(boolv),
                    transaction_type: r.u32("transaction_type"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalWithdrawals,
        event_name: Name::ExecutionCanonicalWithdrawals,
        config: |c| &c.withdrawals,
        cryo_name: "withdrawals",
        module: "cannon/event/execution/withdrawals",
        label: "withdrawals",
        collect_label: "withdrawals",
        columns: &[
            "block_number",
            "withdrawal_index",
            "validator_index",
            "address",
            "amount",
        ],
        collect: Collect::Scalar,
        check: None,
        fields: &[
            ("block_number", Int),
            ("withdrawal_index", Int),
            ("validator_index", Int),
            ("address", Str),
            ("amount", Int),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalWithdrawals(x::ExecutionCanonicalWithdrawals {
                withdrawals: map_rows(rows, index, |r, _| x::ExecutionWithdrawal {
                    block_number: r.u("block_number"),
                    withdrawal_index: r.u("withdrawal_index"),
                    validator_index: r.u("validator_index"),
                    address: r.s("address"),
                    amount: r.u("amount"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalTransactionGas,
        event_name: Name::ExecutionCanonicalTransactionGas,
        config: |c| &c.transaction_gas,
        cryo_name: "gas_dimensions",
        module: "cannon/event/execution/transaction_gas",
        label: "transaction gas",
        collect_label: "gas dimensions",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "gas_used",
            "execution_gas_used",
            "state_gas_used",
            "gas_refund",
            "state_gas_refund",
        ],
        collect: Collect::Scalar,
        check: None,
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("gas_used_string", Str),
            ("execution_gas_used_string", Str),
            ("state_gas_used_string", Str),
            ("gas_refund_string", Str),
            ("state_gas_refund_string", Str),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalTransactionGas(x::ExecutionCanonicalTransactionGas {
                transaction_gas: map_rows(rows, index, |r, _| x::ExecutionTransactionGas {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    gas_used: r.s("gas_used_string"),
                    execution_gas_used: r.opt_s("execution_gas_used_string"),
                    state_gas_used: r.opt_s("state_gas_used_string"),
                    gas_refund: r.opt_s("gas_refund_string"),
                    state_gas_refund: r.opt_s("state_gas_refund_string"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalCodeDiffs,
        event_name: Name::ExecutionCanonicalCodeDiffs,
        config: |c| &c.code_diffs,
        cryo_name: "code_diffs",
        module: "cannon/event/execution/code_diffs",
        label: "code diffs",
        collect_label: "code diffs",
        columns: &[
            "block_number",
            "transaction_index",
            "transaction_hash",
            "address",
            "from_value",
            "to_value",
        ],
        collect: Collect::Scalar,
        check: None,
        fields: &[
            ("block_number", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("from_value", Str),
            ("to_value", Str),
        ],
        stamps_internal_index: true,
        payload: |rows, index| {
            D::ExecutionCanonicalCodeDiffs(x::ExecutionCanonicalCodeDiffs {
                code_diffs: map_rows(rows, index, |r, i| x::ExecutionCodeDiff {
                    block_number: r.u("block_number"),
                    transaction_index: r.u("transaction_index"),
                    transaction_hash: r.s("transaction_hash"),
                    internal_index: i,
                    address: r.s("address"),
                    from_value: r.s("from_value"),
                    to_value: r.s("to_value"),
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
        collect: Collect::Scalar,
        check: None,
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
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalBalAccounts,
        event_name: Name::ExecutionCanonicalBalAccounts,
        config: |c| &c.bal_accounts,
        cryo_name: "bal_accounts",
        module: "cannon/event/execution/bal_accounts",
        label: "block access list accounts",
        collect_label: "block access list accounts",
        columns: &[
            "block_number",
            "address",
            "n_storage_changes",
            "n_storage_reads",
            "n_balance_changes",
            "n_nonce_changes",
            "n_code_changes",
        ],
        collect: Collect::BlockAccessList,
        check: None,
        fields: &[
            ("block_number", Int),
            ("address", Str),
            ("n_storage_changes", Int),
            ("n_storage_reads", Int),
            ("n_balance_changes", Int),
            ("n_nonce_changes", Int),
            ("n_code_changes", Int),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalBalAccounts(x::ExecutionCanonicalBalAccounts {
                bal_accounts: map_rows(rows, index, |r, _| x::ExecutionBalAccount {
                    block_number: r.u("block_number"),
                    address: r.s("address"),
                    n_storage_changes: r.u32("n_storage_changes"),
                    n_storage_reads: r.u32("n_storage_reads"),
                    n_balance_changes: r.u32("n_balance_changes"),
                    n_nonce_changes: r.u32("n_nonce_changes"),
                    n_code_changes: r.u32("n_code_changes"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalBalStorageChanges,
        event_name: Name::ExecutionCanonicalBalStorageChanges,
        config: |c| &c.bal_storage_changes,
        cryo_name: "bal_storage_changes",
        module: "cannon/event/execution/bal_storage_changes",
        label: "block access list storage changes",
        collect_label: "block access list storage changes",
        columns: &[
            "block_number",
            "block_access_index",
            "transaction_index",
            "transaction_hash",
            "address",
            "slot",
            "new_value",
        ],
        collect: Collect::BlockAccessList,
        check: None,
        fields: &[
            ("block_number", Int),
            ("block_access_index", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("slot", Str),
            ("new_value", Str),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalBalStorageChanges(x::ExecutionCanonicalBalStorageChanges {
                bal_storage_changes: map_rows(rows, index, |r, _| x::ExecutionBalStorageChange {
                    block_number: r.u("block_number"),
                    block_access_index: r.u("block_access_index"),
                    transaction_index: r.opt_u("transaction_index").and_then(u64v),
                    transaction_hash: r.opt_s("transaction_hash"),
                    address: r.s("address"),
                    slot: r.s("slot"),
                    new_value: r.s("new_value"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalBalStorageReads,
        event_name: Name::ExecutionCanonicalBalStorageReads,
        config: |c| &c.bal_storage_reads,
        cryo_name: "bal_storage_reads",
        module: "cannon/event/execution/bal_storage_reads",
        label: "block access list storage reads",
        collect_label: "block access list storage reads",
        columns: &["block_number", "address", "slot"],
        collect: Collect::BlockAccessList,
        check: None,
        fields: &[("block_number", Int), ("address", Str), ("slot", Str)],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalBalStorageReads(x::ExecutionCanonicalBalStorageReads {
                bal_storage_reads: map_rows(rows, index, |r, _| x::ExecutionBalStorageRead {
                    block_number: r.u("block_number"),
                    address: r.s("address"),
                    slot: r.s("slot"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalBalBalanceChanges,
        event_name: Name::ExecutionCanonicalBalBalanceChanges,
        config: |c| &c.bal_balance_changes,
        cryo_name: "bal_balance_changes",
        module: "cannon/event/execution/bal_balance_changes",
        label: "block access list balance changes",
        collect_label: "block access list balance changes",
        columns: &[
            "block_number",
            "block_access_index",
            "transaction_index",
            "transaction_hash",
            "address",
            "new_balance",
        ],
        collect: Collect::BlockAccessList,
        check: None,
        fields: &[
            ("block_number", Int),
            ("block_access_index", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("new_balance_string", Str),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalBalBalanceChanges(x::ExecutionCanonicalBalBalanceChanges {
                bal_balance_changes: map_rows(rows, index, |r, _| x::ExecutionBalBalanceChange {
                    block_number: r.u("block_number"),
                    block_access_index: r.u("block_access_index"),
                    transaction_index: r.opt_u("transaction_index").and_then(u64v),
                    transaction_hash: r.opt_s("transaction_hash"),
                    address: r.s("address"),
                    new_balance: r.s("new_balance_string"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalBalNonceChanges,
        event_name: Name::ExecutionCanonicalBalNonceChanges,
        config: |c| &c.bal_nonce_changes,
        cryo_name: "bal_nonce_changes",
        module: "cannon/event/execution/bal_nonce_changes",
        label: "block access list nonce changes",
        collect_label: "block access list nonce changes",
        columns: &[
            "block_number",
            "block_access_index",
            "transaction_index",
            "transaction_hash",
            "address",
            "new_nonce",
        ],
        collect: Collect::BlockAccessList,
        check: None,
        fields: &[
            ("block_number", Int),
            ("block_access_index", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("new_nonce", Int),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalBalNonceChanges(x::ExecutionCanonicalBalNonceChanges {
                bal_nonce_changes: map_rows(rows, index, |r, _| x::ExecutionBalNonceChange {
                    block_number: r.u("block_number"),
                    block_access_index: r.u("block_access_index"),
                    transaction_index: r.opt_u("transaction_index").and_then(u64v),
                    transaction_hash: r.opt_s("transaction_hash"),
                    address: r.s("address"),
                    new_nonce: r.u("new_nonce"),
                }),
            })
        },
    },
    Dataset {
        cannon_type: CannonType::ExecutionCanonicalBalCodeChanges,
        event_name: Name::ExecutionCanonicalBalCodeChanges,
        config: |c| &c.bal_code_changes,
        cryo_name: "bal_code_changes",
        module: "cannon/event/execution/bal_code_changes",
        label: "block access list code changes",
        collect_label: "block access list code changes",
        columns: &[
            "block_number",
            "block_access_index",
            "transaction_index",
            "transaction_hash",
            "address",
            "new_code",
        ],
        collect: Collect::BlockAccessList,
        check: None,
        fields: &[
            ("block_number", Int),
            ("block_access_index", Int),
            ("transaction_index", Int),
            ("transaction_hash", Str),
            ("address", Str),
            ("new_code", Str),
        ],
        stamps_internal_index: false,
        payload: |rows, index| {
            D::ExecutionCanonicalBalCodeChanges(x::ExecutionCanonicalBalCodeChanges {
                bal_code_changes: map_rows(rows, index, |r, _| x::ExecutionBalCodeChange {
                    block_number: r.u("block_number"),
                    block_access_index: r.u("block_access_index"),
                    transaction_index: r.opt_u("transaction_index").and_then(u64v),
                    transaction_hash: r.opt_s("transaction_hash"),
                    address: r.s("address"),
                    new_code: r.s("new_code"),
                }),
            })
        },
    },
];

impl Dataset {
    pub(crate) fn read<'a>(&self, frame: &'a Frame) -> Result<Rows<'a>> {
        let rows = rows::read(frame, self.fields)?;
        if let Some(check) = self.check {
            check(&rows)?;
        }
        Ok(rows)
    }

    pub(crate) fn payloads<'a>(&self, rows: &'a Rows<'a>, size: usize) -> Vec<D> {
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
        parent_beacon_block_root: r.opt_s("parent_beacon_block_root"),
        requests_hash: r.opt_s("requests_hash"),
        block_access_list_hash: r.opt_s("block_access_list_hash"),
        slot_number: r.opt_u("slot_number").and_then(u64v),
        uncles_hash: r.opt_s("uncles_hash"),
        transactions_root: r.opt_s("transactions_root"),
        receipts_root: r.opt_s("receipts_root"),
        logs_bloom: r.opt_s("logs_bloom"),
        mix_hash: r.opt_s("mix_hash"),
        nonce: r.opt_s("nonce"),
        withdrawals_root: r.opt_s("withdrawals_root"),
        size: r.opt_u("size").and_then(u64v),
        difficulty: r.opt_u("difficulty").and_then(u64v),
        total_difficulty: r.opt_s("total_difficulty_string"),
    }
}

fn decode_hex_utf8(s: &str) -> Option<String> {
    let raw = alloy_primitives::hex::decode(s).ok()?;
    String::from_utf8(raw).ok()
}

#[expect(
    deprecated,
    reason = "the superseded fee fields are still written so a reader that predates the wrappers keeps seeing what it always saw"
)]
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
        max_priority_fee_per_gas_value: r.opt_u("max_priority_fee_per_gas").and_then(u64v),
        max_fee_per_gas_value: r.opt_u("max_fee_per_gas").and_then(u64v),
        success: r.b("success"),
        n_input_bytes: r.u32("n_input_bytes"),
        n_input_zero_bytes: r.u32("n_input_zero_bytes"),
        n_input_nonzero_bytes: r.u32("n_input_nonzero_bytes"),
        max_fee_per_blob_gas: r.opt_u("max_fee_per_blob_gas").and_then(u64v),
        blob_versioned_hashes: hex_entries(r.str_ref("blob_versioned_hashes"), 32),
        authorization_list: authorizations(r),
        n_access_list_addresses: r.opt_u("n_access_list_addresses").and_then(|n| u32v(n as u32)),
        access_list_addresses: hex_entries(r.str_ref("access_list_addresses"), 20),
        access_list_storage_key_counts: hex_entries(r.str_ref("access_list_storage_key_counts"), 4)
            .iter()
            .map(|count| u32_from_hex(count))
            .collect(),
        access_list_storage_keys: hex_entries(r.str_ref("access_list_storage_keys"), 32),
    }
}

fn u32_from_hex(hex: &str) -> u32 {
    u32::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap_or_default()
}

/// cryo concatenates the entries of a transaction's lists into one value each, so a short or long
/// one would split into entries that do not line up: a chain ID list one byte short loses a whole
/// authorisation, and an address list short by one entry leaves an authorisation with no address.
/// The counts cryo also collects say how many entries to expect, so a range whose lists disagree
/// with them fails rather than writing rows that quietly lost or gained an entry.
fn transaction_lists(rows: &Rows<'_>) -> Result<()> {
    for r in rows.iter() {
        let hash = r.s("transaction_hash");
        let authorizations = r.opt_u("n_authorizations").unwrap_or(0) as usize;
        for (name, width) in [
            ("authorization_chain_ids", 32),
            ("authorization_addresses", 20),
            ("authorization_nonces", 8),
            ("authorization_authorities", 20),
        ] {
            check_entries(&hash, name, r.str_ref(name), width, authorizations)?;
        }

        let addresses = r.opt_u("n_access_list_addresses").unwrap_or(0) as usize;
        check_entries(
            &hash,
            "access_list_addresses",
            r.str_ref("access_list_addresses"),
            20,
            addresses,
        )?;
        check_entries(
            &hash,
            "access_list_storage_key_counts",
            r.str_ref("access_list_storage_key_counts"),
            4,
            addresses,
        )?;
        let keys: usize = hex_entries(r.str_ref("access_list_storage_key_counts"), 4)
            .iter()
            .map(|count| u32_from_hex(count) as usize)
            .sum();
        check_entries(
            &hash,
            "access_list_storage_keys",
            r.str_ref("access_list_storage_keys"),
            32,
            keys,
        )?;
    }
    Ok(())
}

fn check_entries(hash: &str, name: &str, hex: &str, width: usize, expected: usize) -> Result<()> {
    let digits = hex.strip_prefix("0x").unwrap_or(hex).len();
    if digits != expected * width * 2 {
        anyhow::bail!(
            "transaction {hash} has {digits} hex digits of {name}, not the {} of {expected} entries \
             of {width} bytes",
            expected * width * 2
        );
    }
    Ok(())
}

/// cryo returns a list of fixed-width values as one hex string, so an entry is a slice of it.
fn hex_entries(hex: &str, width: usize) -> Vec<String> {
    let digits = hex.strip_prefix("0x").unwrap_or(hex);
    digits
        .as_bytes()
        .chunks_exact(width * 2)
        .map(|entry| format!("0x{}", String::from_utf8_lossy(entry)))
        .collect()
}

fn authorizations(r: &Row<'_>) -> Vec<x::ExecutionSetCodeAuthorization> {
    let chain_ids = hex_entries(r.str_ref("authorization_chain_ids"), 32);
    let addresses = hex_entries(r.str_ref("authorization_addresses"), 20);
    let nonces = hex_entries(r.str_ref("authorization_nonces"), 8);
    let authorities = hex_entries(r.str_ref("authorization_authorities"), 20);
    chain_ids
        .iter()
        .enumerate()
        .map(|(i, chain_id)| x::ExecutionSetCodeAuthorization {
            chain_id: decimal(chain_id),
            address: addresses.get(i).cloned().unwrap_or_default(),
            nonce: alloy_primitives::U256::from_str_radix(
                nonces.get(i).map_or("", |n| n.trim_start_matches("0x")),
                16,
            )
            .map_or(0, |n| n.saturating_to()),
            authority: authorities
                .get(i)
                .filter(|authority| !is_zero_address(authority))
                .cloned()
                .unwrap_or_default(),
        })
        .collect()
}

/// cryo writes the zero address for an authorisation whose signature does not recover, because its
/// column is a fixed-width concatenation and an empty value has no width. The event carries the
/// empty string for it instead, as the consensus-layer table does, since the zero address is a
/// real account.
fn is_zero_address(address: &str) -> bool {
    address
        .trim_start_matches("0x")
        .bytes()
        .all(|digit| digit == b'0')
}

fn decimal(hex: &str) -> String {
    alloy_primitives::U256::from_str_radix(hex.trim_start_matches("0x"), 16)
        .map_or_else(|_| String::new(), |value| value.to_string())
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

#[cfg(test)]
mod tests {
    use super::{super::rows::Col, *};

    fn rows<'a>(columns: Vec<(&'static str, Col<'a>)>) -> Rows<'a> {
        let len = columns
            .iter()
            .map(|(_, col)| match col {
                Col::Str(v) => v.len(),
                Col::Int(v) => v.len(),
                Col::Bool(v) => v.len(),
                Col::Missing => 0,
            })
            .max()
            .unwrap_or(0);
        Rows::new(len, columns.into_iter().collect())
    }

    fn strs<'a>(values: &[Option<&'a str>]) -> Col<'a> {
        Col::Str(values.to_vec())
    }

    fn ints(values: &[Option<u64>]) -> Col<'static> {
        Col::Int(values.to_vec())
    }

    fn dataset(cryo_name: &str) -> &'static Dataset {
        ALL.iter().find(|d| d.cryo_name == cryo_name).unwrap()
    }

    #[test]
    fn blocks_map_to_events() {
        let rows = rows(vec![
            ("block_number", ints(&[Some(7), Some(8), None])),
            ("block_hash", strs(&[Some("0xaa"), Some("0xbb"), Some("0xcc")])),
            ("author", strs(&[Some("0x01"), None, Some("0x03")])),
            ("gas_used", ints(&[Some(1), Some(2), Some(3)])),
            ("extra_data", strs(&[Some("0x"), Some("0x6869"), Some("0xff00")])),
            ("timestamp", ints(&[Some(1_700_000_000), Some(0), Some(5)])),
            ("base_fee_per_gas", ints(&[Some(9), None, None])),
            ("blob_gas_used", ints(&[Some(0), None, Some(4)])),
        ]);

        let payloads = dataset("blocks").payloads(&rows, 2);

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
        let rows = rows(vec![
            (
                "block_number",
                ints(&[Some(5), Some(5), Some(5), Some(5), Some(6)]),
            ),
            (
                "transaction_hash",
                strs(&[Some("0x1"), Some("0x1"), Some("0x2"), Some("0x1"), Some("0x1")]),
            ),
            ("log_index", ints(&[Some(0), Some(1), Some(2), Some(3), Some(0)])),
            (
                "topic0",
                strs(&[None, Some("0xdd"), Some("0xdd"), Some("0xdd"), Some("0xdd")]),
            ),
            ("topic1", strs(&[None, Some("0x11"), None, None, None])),
            ("data", strs(&[Some("0x"), Some("0x00"), None, None, None])),
        ]);

        let payloads = dataset("logs").payloads(&rows, 100);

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
        let rows = rows(vec![
            ("block_number", ints(&[Some(1), Some(1), Some(2)])),
            ("transaction_index", ints(&[Some(0), Some(1), Some(0)])),
            ("to_address", strs(&[None, Some("0xto"), Some("0xto")])),
            (
                "value_string",
                strs(&[Some("1000000000000000000000"), Some("0"), None]),
            ),
            ("success", Col::Bool(vec![Some(true), Some(false), None])),
            ("transaction_type", ints(&[Some(2), Some(0), Some(3)])),
        ]);

        let payloads = dataset("transactions").payloads(&rows, 2);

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

    // The four state diff datasets share a shape: an account, the value it held before and the
    // value it holds after, stamped with an index within the block. They read different columns
    // for it, so each is exercised with the columns cryo gives that dataset: balance_diffs the
    // u256 columns rendered as decimal strings, nonce_diffs integers, the other two raw hex.
    #[test]
    fn the_state_diff_datasets_map_an_account_and_both_values() {
        fn diffs(payload: &D) -> Vec<String> {
            fn row(
                block_number: u64,
                transaction_index: u64,
                transaction_hash: &str,
                internal_index: u32,
                address: &str,
                from_value: &str,
                to_value: &str,
            ) -> String {
                format!(
                    "{block_number} {transaction_index} {transaction_hash} {internal_index} \
                     {address} {from_value}->{to_value}"
                )
            }

            match payload {
                D::ExecutionCanonicalBalanceDiffs(p) => p
                    .balance_diffs
                    .iter()
                    .map(|d| {
                        row(
                            d.block_number,
                            d.transaction_index,
                            &d.transaction_hash,
                            d.internal_index,
                            &d.address,
                            &d.from_value,
                            &d.to_value,
                        )
                    })
                    .collect(),
                D::ExecutionCanonicalStorageDiffs(p) => p
                    .storage_diffs
                    .iter()
                    .map(|d| {
                        row(
                            d.block_number,
                            d.transaction_index,
                            &d.transaction_hash,
                            d.internal_index,
                            &d.address,
                            &d.from_value,
                            &d.to_value,
                        )
                    })
                    .collect(),
                D::ExecutionCanonicalNonceDiffs(p) => p
                    .nonce_diffs
                    .iter()
                    .map(|d| {
                        row(
                            d.block_number,
                            d.transaction_index,
                            &d.transaction_hash,
                            d.internal_index,
                            &d.address,
                            &d.from_value.to_string(),
                            &d.to_value.to_string(),
                        )
                    })
                    .collect(),
                D::ExecutionCanonicalCodeDiffs(p) => p
                    .code_diffs
                    .iter()
                    .map(|d| {
                        row(
                            d.block_number,
                            d.transaction_index,
                            &d.transaction_hash,
                            d.internal_index,
                            &d.address,
                            &d.from_value,
                            &d.to_value,
                        )
                    })
                    .collect(),
                _ => Vec::new(),
            }
        }

        let cases = [
            (
                "balance_diffs",
                "from_value_string",
                "to_value_string",
                strs(&[Some("1000000000000000000"), Some("0")]),
                strs(&[Some("0"), Some("2000000000000000000")]),
                ["1000000000000000000", "0", "0", "2000000000000000000"],
            ),
            (
                "storage_diffs",
                "from_value",
                "to_value",
                strs(&[Some("0x00"), Some("0x01")]),
                strs(&[Some("0x01"), Some("0x00")]),
                ["0x00", "0x01", "0x01", "0x00"],
            ),
            (
                "nonce_diffs",
                "from_value",
                "to_value",
                ints(&[Some(0), Some(41)]),
                ints(&[Some(1), Some(42)]),
                ["0", "1", "41", "42"],
            ),
            (
                "code_diffs",
                "from_value",
                "to_value",
                strs(&[Some("0x"), Some("0xef0100dead")]),
                strs(&[Some("0xef0100beef"), Some("0x")]),
                ["0x", "0xef0100beef", "0xef0100dead", "0x"],
            ),
        ];

        for (name, from_column, to_column, from_values, to_values, expected) in cases {
            let rows = rows(vec![
                ("block_number", ints(&[Some(9), Some(9)])),
                ("transaction_index", ints(&[Some(0), Some(1)])),
                ("transaction_hash", strs(&[Some("0x1"), Some("0x2")])),
                ("address", strs(&[Some("0xaa"), Some("0xbb")])),
                (from_column, from_values),
                (to_column, to_values),
            ]);

            let payloads = dataset(name).payloads(&rows, 100);

            let [payload] = payloads.as_slice() else {
                unreachable!("{name} payload");
            };
            let [first, second, third, fourth] = expected;
            assert_eq!(
                diffs(payload),
                vec![
                    format!("9 0 0x1 1 0xaa {first}->{second}"),
                    format!("9 1 0x2 1 0xbb {third}->{fourth}"),
                ],
                "{name}"
            );
        }
    }

    // A transaction type that signs a gas price has no fee cap, and a type 2 transaction may cap
    // its tip at zero. Both used to be 0.
    #[test]
    #[expect(
        deprecated,
        reason = "the superseded fee fields are still written, zero where the value is absent"
    )]
    fn a_transaction_without_a_fee_cap_is_not_one_that_caps_at_zero() {
        let rows = rows(vec![
            ("transaction_type", ints(&[Some(0), Some(2)])),
            ("max_priority_fee_per_gas", ints(&[None, Some(0)])),
            ("max_fee_per_gas", ints(&[None, Some(7)])),
        ]);

        let payloads = dataset("transactions").payloads(&rows, 100);

        let [D::ExecutionCanonicalTransaction(payload)] = payloads.as_slice() else {
            unreachable!("transactions payload");
        };
        let [legacy, dynamic] = payload.transactions.as_slice() else {
            unreachable!("two transactions");
        };
        assert_eq!(legacy.max_priority_fee_per_gas_value, None);
        assert_eq!(legacy.max_fee_per_gas_value, None);
        assert_eq!(dynamic.max_priority_fee_per_gas_value.map(|v| v.value), Some(0));
        assert_eq!(dynamic.max_fee_per_gas_value.map(|v| v.value), Some(7));
        assert_eq!((legacy.max_fee_per_gas, dynamic.max_fee_per_gas), (0, 7));
    }

    // cryo hands a list back as one hex string of fixed-width entries, so a transaction with two
    // authorisations has to split into two, each field lining up with the others by position.
    #[test]
    fn a_transaction_splits_its_authorisation_list_by_width() {
        let rows = rows(vec![
            (
                "authorization_chain_ids",
                strs(&[Some(
                    "0x00000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000aa36a7",
                )]),
            ),
            (
                "authorization_addresses",
                strs(&[Some(
                    "0x11111111111111111111111111111111111111112222222222222222222222222222222222222222",
                )]),
            ),
            (
                "authorization_nonces",
                strs(&[Some("0x0000000000000005000000000000000c")]),
            ),
            (
                "authorization_authorities",
                strs(&[Some(
                    "0x33333333333333333333333333333333333333330000000000000000000000000000000000000000",
                )]),
            ),
        ]);

        let payloads = dataset("transactions").payloads(&rows, 100);

        let [D::ExecutionCanonicalTransaction(payload)] = payloads.as_slice() else {
            unreachable!("transactions payload");
        };
        let [first, second] = payload.transactions[0].authorization_list.as_slice() else {
            unreachable!("two authorisations");
        };
        assert_eq!(first.chain_id, "1");
        assert_eq!(first.address, "0x1111111111111111111111111111111111111111");
        assert_eq!(first.nonce, 5);
        assert_eq!(first.authority, "0x3333333333333333333333333333333333333333");
        // Sepolia, and an entry whose signature did not recover: cryo writes the zero address
        // for it because its column has a fixed width, and the event carries nothing.
        assert_eq!(second.chain_id, "11155111");
        assert_eq!(second.nonce, 12);
        assert_eq!(second.authority, "");
    }

    // A transaction's access list is three lists: the addresses, how many keys each claims, and
    // the keys of all of them concatenated, so the keys only mean anything split by the counts.
    #[test]
    fn a_transaction_splits_its_access_list_keys_by_address() {
        let keys = format!("0x{}{}{}", "a".repeat(64), "b".repeat(64), "c".repeat(64));
        let rows = rows(vec![
            ("n_access_list_addresses", ints(&[Some(2)])),
            (
                "access_list_addresses",
                strs(&[Some(
                    "0x11111111111111111111111111111111111111112222222222222222222222222222222222222222",
                )]),
            ),
            (
                "access_list_storage_key_counts",
                strs(&[Some("0x0000000200000001")]),
            ),
            ("access_list_storage_keys", strs(&[Some(&keys)])),
        ]);

        let payloads = dataset("transactions").payloads(&rows, 100);

        let [D::ExecutionCanonicalTransaction(payload)] = payloads.as_slice() else {
            unreachable!("transactions payload");
        };
        let transaction = &payload.transactions[0];
        assert_eq!(transaction.n_access_list_addresses.map(|v| v.value), Some(2));
        assert_eq!(
            transaction.access_list_addresses,
            vec![
                "0x1111111111111111111111111111111111111111",
                "0x2222222222222222222222222222222222222222"
            ]
        );
        assert_eq!(transaction.access_list_storage_key_counts, vec![2, 1]);
        assert_eq!(
            transaction.access_list_storage_keys,
            vec![
                format!("0x{}", "a".repeat(64)),
                format!("0x{}", "b".repeat(64)),
                format!("0x{}", "c".repeat(64)),
            ]
        );
    }

    #[test]
    fn a_transaction_without_authorisations_or_an_access_list_has_neither() {
        let rows = rows(vec![("block_number", ints(&[Some(1)]))]);

        let payloads = dataset("transactions").payloads(&rows, 100);

        let [D::ExecutionCanonicalTransaction(payload)] = payloads.as_slice() else {
            unreachable!("transactions payload");
        };
        let transaction = &payload.transactions[0];
        assert_eq!(transaction.authorization_list.len(), 0);
        assert_eq!(transaction.blob_versioned_hashes.len(), 0);
        assert!(transaction.n_access_list_addresses.is_none());
        assert_eq!(transaction.access_list_storage_keys.len(), 0);
    }

    // A list that does not hold the number of entries cryo counted would split into entries that
    // do not line up with each other, and every value in them would read as a real one.
    #[test]
    fn a_transaction_list_that_disagrees_with_its_count_fails_the_range() {
        let chain_ids = format!("0x{}", "0".repeat(128));
        let authorities = format!("0x{}", "3".repeat(80));
        let short = rows(vec![
            ("transaction_hash", strs(&[Some("0xdead")])),
            ("n_authorizations", ints(&[Some(2)])),
            ("authorization_chain_ids", strs(&[Some(&chain_ids)])),
            (
                "authorization_addresses",
                strs(&[Some("0x1111111111111111111111111111111111111111")]),
            ),
            (
                "authorization_nonces",
                strs(&[Some("0x00000000000000050000000000000006")]),
            ),
            ("authorization_authorities", strs(&[Some(&authorities)])),
        ]);

        let err = transaction_lists(&short).unwrap_err().to_string();
        assert!(
            err.contains("transaction 0xdead has 40 hex digits of authorization_addresses"),
            "{err}"
        );

        let one_key = format!("0x{}", "a".repeat(64));
        let keys_short = rows(vec![
            ("transaction_hash", strs(&[Some("0xbeef")])),
            ("n_access_list_addresses", ints(&[Some(1)])),
            (
                "access_list_addresses",
                strs(&[Some("0x1111111111111111111111111111111111111111")]),
            ),
            ("access_list_storage_key_counts", strs(&[Some("0x00000002")])),
            ("access_list_storage_keys", strs(&[Some(&one_key)])),
        ]);

        let err = transaction_lists(&keys_short).unwrap_err().to_string();
        assert!(
            err.contains("transaction 0xbeef has 64 hex digits of access_list_storage_keys"),
            "{err}"
        );
    }

    #[test]
    fn a_transaction_whose_lists_match_their_counts_is_accepted() {
        let chain_id = format!("0x{}", "0".repeat(64));
        let rows = rows(vec![
            ("n_authorizations", ints(&[Some(1)])),
            ("authorization_chain_ids", strs(&[Some(&chain_id)])),
            (
                "authorization_addresses",
                strs(&[Some("0x1111111111111111111111111111111111111111")]),
            ),
            ("authorization_nonces", strs(&[Some("0x0000000000000005")])),
            (
                "authorization_authorities",
                strs(&[Some("0x3333333333333333333333333333333333333333")]),
            ),
            ("n_access_list_addresses", ints(&[Some(0)])),
        ]);

        transaction_lists(&rows).unwrap();
    }

    // Every block before EIP-8037 reports no split, and 0 is a real value for all four
    // dimensions, so an absent one has to come out absent rather than as zero.
    #[test]
    fn a_transaction_before_the_gas_split_has_the_receipt_figure_and_nothing_else() {
        let rows = rows(vec![
            ("block_number", ints(&[Some(9), Some(9)])),
            ("transaction_index", ints(&[Some(0), Some(1)])),
            ("transaction_hash", strs(&[Some("0x1"), Some("0x2")])),
            ("gas_used_string", strs(&[Some("21000"), Some("54321")])),
            ("execution_gas_used_string", strs(&[None, Some("0")])),
            ("state_gas_used_string", strs(&[None, Some("54321")])),
            ("gas_refund_string", strs(&[None, Some("0")])),
            ("state_gas_refund_string", strs(&[None, Some("4800")])),
        ]);

        let payloads = dataset("gas_dimensions").payloads(&rows, 100);

        let [D::ExecutionCanonicalTransactionGas(payload)] = payloads.as_slice() else {
            unreachable!("transaction gas payload");
        };
        let [before, after] = payload.transaction_gas.as_slice() else {
            unreachable!("two transactions");
        };
        assert_eq!((before.block_number, before.transaction_index), (9, 0));
        assert_eq!(before.gas_used, "21000");
        assert!(
            before.execution_gas_used.is_none()
                && before.state_gas_used.is_none()
                && before.gas_refund.is_none()
                && before.state_gas_refund.is_none()
        );
        assert_eq!(after.gas_used, "54321");
        assert_eq!(
            after.execution_gas_used.as_ref().map(|v| v.value.as_str()),
            Some("0")
        );
        assert_eq!(
            after.state_gas_used.as_ref().map(|v| v.value.as_str()),
            Some("54321")
        );
        assert_eq!(after.gas_refund.as_ref().map(|v| v.value.as_str()), Some("0"));
        assert_eq!(
            after.state_gas_refund.as_ref().map(|v| v.value.as_str()),
            Some("4800")
        );
    }

    #[test]
    fn an_empty_collection_produces_no_payloads() {
        assert_eq!(dataset("blocks").payloads(&rows(Vec::new()), 100).len(), 0);
    }

    #[test]
    fn every_dataset_maps_a_row_of_nulls() {
        for dataset in &ALL {
            let rows = rows(
                dataset
                    .fields
                    .iter()
                    .map(|(name, kind)| {
                        let col = match kind {
                            Str => Col::Str(vec![None]),
                            Int => Col::Int(vec![None]),
                            Bool => Col::Bool(vec![None]),
                        };
                        (*name, col)
                    })
                    .collect(),
            );

            let payloads = dataset.payloads(&rows, 100);

            assert_eq!(payloads.len(), 1, "{}", dataset.cryo_name);
        }
    }
}
