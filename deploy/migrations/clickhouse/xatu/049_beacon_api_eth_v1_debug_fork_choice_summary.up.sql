CREATE TABLE IF NOT EXISTS beacon_api_eth_v1_debug_fork_choice_summary_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(3) COMMENT 'When the sentry requested the fork choice dump from its beacon node, with millisecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `trigger` LowCardinality(String) COMMENT 'Why the dump was taken: interval for the scheduled polls, reorg for the dump taken after a chain reorg event',
    `wallclock_slot` UInt32 COMMENT 'Slot number of the wall clock when the dump was requested' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_slot_start_date_time` DateTime COMMENT 'Start date and time of the wall clock slot when the dump was requested' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_epoch` UInt32 COMMENT 'Epoch number of the wall clock when the dump was requested' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_epoch_start_date_time` DateTime COMMENT 'Start date and time of the wall clock epoch when the dump was requested' CODEC(DoubleDelta, ZSTD(1)),
    `requested_at_slot_start_diff_ms` UInt32 COMMENT 'Milliseconds from the start of the wall clock slot to the request' CODEC(ZSTD(1)),
    `request_duration_ms` Nullable(UInt32) COMMENT 'Milliseconds the beacon node took to answer, NULL for rows backfilled from Forky' CODEC(ZSTD(1)),
    `justified_epoch` UInt32 COMMENT 'Epoch of the justified checkpoint in the node''s fork choice store' CODEC(DoubleDelta, ZSTD(1)),
    `justified_root` FixedString(66) COMMENT 'Block root of the justified checkpoint in the node''s fork choice store' CODEC(ZSTD(1)),
    `finalized_epoch` UInt32 COMMENT 'Epoch of the finalized checkpoint in the node''s fork choice store' CODEC(DoubleDelta, ZSTD(1)),
    `finalized_root` FixedString(66) COMMENT 'Block root of the finalized checkpoint in the node''s fork choice store' CODEC(ZSTD(1)),
    `heaviest_block_root` FixedString(66) COMMENT 'Heaviest block in the dump, which is not necessarily the node''s head: from the justified checkpoint block, the heaviest child at each step, ties to the newer slot and then the higher root, skipping invalid blocks, without the viability check. Lighthouse, Grandine and at times Teku leave proposer boost out of the weights they report, so during a slot whose block has a competing sibling it can be the block the node is about to leave. The node''s own head is in beacon_api_eth_v1_events_head' CODEC(ZSTD(1)),
    `heaviest_slot` UInt32 COMMENT 'Slot of heaviest_block_root' CODEC(DoubleDelta, ZSTD(1)),
    `heaviest_weight` UInt64 COMMENT 'Fork choice weight of heaviest_block_root as the client reports it, in Gwei. It may include proposer boost' CODEC(ZSTD(1)),
    `client_head_block_root` Nullable(FixedString(66)) COMMENT 'Head the client reports in its dump: head_root from Prysm, current_slot_head from Nimbus, NULL for clients that report none. For every client the head is also in beacon_api_eth_v1_events_head' CODEC(ZSTD(1)),
    `newest_slot` UInt32 COMMENT 'Highest block slot in the dump. Above heaviest_slot, the node holds a newer block off the heaviest chain, as when a boosted block is not yet weighted' CODEC(DoubleDelta, ZSTD(1)),
    `node_count` UInt32 COMMENT 'Fork choice nodes in the dump. After Gloas a block can have several nodes, one per payload status' CODEC(ZSTD(1)),
    `block_count` UInt32 COMMENT 'Distinct blocks in the dump' CODEC(ZSTD(1)),
    `oldest_slot` UInt32 COMMENT 'Lowest block slot in the dump, which shows how far back the client keeps blocks' CODEC(DoubleDelta, ZSTD(1)),
    `optimistic_block_count` UInt32 COMMENT 'Blocks in the dump whose execution payload is not yet verified' CODEC(ZSTD(1)),
    `invalid_block_count` UInt32 COMMENT 'Blocks in the dump whose execution payload is invalid' CODEC(ZSTD(1)),
    `branch_count` UInt32 COMMENT 'Branches the node still holds: blocks without children that descend from its finalized checkpoint block, or from the oldest blocks when the dump does not hold that block' CODEC(ZSTD(1)),
    `branch_tip_roots` Array(FixedString(66)) COMMENT 'Block root of each branch''s newest block, at most 32 branches: the branch holding heaviest_block_root first, then by branch_weights descending and slot descending' CODEC(ZSTD(1)),
    `branch_tip_slots` Array(UInt32) COMMENT 'Slot of each branch''s newest block' CODEC(ZSTD(1)),
    `branch_fork_slots` Array(UInt32) COMMENT 'Slot of the block where each branch leaves the heaviest chain, heaviest_slot for the branch holding heaviest_block_root, and 0 when the branch does not meet that chain within the dump' CODEC(ZSTD(1)),
    `branch_weights` Array(UInt64) COMMENT 'Fork choice weight, as the client reports it, of each branch''s first block after it leaves the heaviest chain, in Gwei. heaviest_weight for the branch holding heaviest_block_root' CODEC(ZSTD(1)),
    `branch_heaviest_chain_weights` Array(UInt64) COMMENT 'Fork choice weight, as the client reports it, of the block on the heaviest chain that follows each branch''s fork point, in Gwei: what the branch competes with. heaviest_weight for the branch holding heaviest_block_root, and 0 both for a zero weight and when the branch does not meet the heaviest chain' CODEC(ZSTD(1)),
    `reorg_slot` Nullable(UInt32) COMMENT 'Slot of the chain reorg event a reorg dump was taken for, NULL for other dumps' CODEC(ZSTD(1)),
    `reorg_depth` Nullable(UInt16) COMMENT 'Depth of the chain reorg event' CODEC(ZSTD(1)),
    `reorg_old_head_block` Nullable(FixedString(66)) COMMENT 'Head block the node left in the chain reorg event' CODEC(ZSTD(1)),
    `reorg_new_head_block` Nullable(FixedString(66)) COMMENT 'Head block the node moved to in the chain reorg event' CODEC(ZSTD(1)),
    `meta_client_name` LowCardinality(String) COMMENT 'Name of the client that generated the event. Backfilled rows carry the node name Forky stored, the sentry name for frames Forky took from Xatu',
    `meta_client_version` LowCardinality(String) COMMENT 'Version of the client that generated the event',
    `meta_client_implementation` LowCardinality(String) COMMENT 'Implementation of the client that generated the event, forky-backfill for rows backfilled from Forky',
    `meta_client_os` LowCardinality(String) COMMENT 'Operating system of the client that generated the event',
    `meta_client_ip` Nullable(IPv6) COMMENT 'IP address of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_city` LowCardinality(String) COMMENT 'City of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_country` LowCardinality(String) COMMENT 'Country of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_country_code` LowCardinality(String) COMMENT 'Country code of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_continent_code` LowCardinality(String) COMMENT 'Continent code of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_longitude` Nullable(Float64) COMMENT 'Longitude of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_latitude` Nullable(Float64) COMMENT 'Latitude of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_autonomous_system_number` Nullable(UInt32) COMMENT 'Autonomous system number of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_autonomous_system_organization` Nullable(String) COMMENT 'Autonomous system organization of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name',
    `meta_consensus_version` LowCardinality(String) COMMENT 'Ethereum consensus client version that generated the event',
    `meta_consensus_version_major` LowCardinality(String) COMMENT 'Ethereum consensus client major version that generated the event',
    `meta_consensus_version_minor` LowCardinality(String) COMMENT 'Ethereum consensus client minor version that generated the event',
    `meta_consensus_version_patch` LowCardinality(String) COMMENT 'Ethereum consensus client patch version that generated the event',
    `meta_consensus_implementation` LowCardinality(String) COMMENT 'Ethereum consensus client implementation that generated the event'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(wallclock_slot_start_date_time))
ORDER BY (meta_network_name, wallclock_slot_start_date_time, meta_client_name, event_date_time, trigger)
COMMENT 'One summary row per beacon node fork choice dump: the checkpoints, the heaviest block and the branches the node held.';

CREATE TABLE IF NOT EXISTS beacon_api_eth_v1_debug_fork_choice_summary ON CLUSTER '{cluster}'
AS beacon_api_eth_v1_debug_fork_choice_summary_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'beacon_api_eth_v1_debug_fork_choice_summary_local', cityHash64(wallclock_slot_start_date_time, meta_network_name, meta_client_name, event_date_time, trigger))
COMMENT 'One summary row per beacon node fork choice dump: the checkpoints, the heaviest block and the branches the node held.';
