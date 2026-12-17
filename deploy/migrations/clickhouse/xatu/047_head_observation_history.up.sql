-- beacon_api_eth_v1_events_head keeps one row per observer and head, replacing
-- older rows on merge, so when an observer leaves a head and returns to it only
-- one event survives. This table keeps, per observer and block, every time a
-- head event for it arrived, filled by a materialized view on inserts into the
-- head table before any merge. It holds no rows from before this migration.

CREATE TABLE IF NOT EXISTS beacon_api_eth_v1_events_head_observation_local ON CLUSTER '{cluster}'
(
    `slot` UInt32 COMMENT 'Slot number of the head block' CODEC(DoubleDelta, ZSTD(1)),
    `slot_start_date_time` DateTime COMMENT 'The wall clock time when the slot started' CODEC(DoubleDelta, ZSTD(1)),
    `epoch` UInt32 COMMENT 'Epoch number of the head block' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),
    `block` FixedString(66) COMMENT 'The beacon block root the observer selected as its head' CODEC(ZSTD(1)),
    `first_seen_date_time` SimpleAggregateFunction(min, DateTime64(3)) COMMENT 'When the client first received a head event for this block from its beacon node (event_date_time of the head table)' CODEC(ZSTD(1)),
    `last_seen_date_time` SimpleAggregateFunction(max, DateTime64(3)) COMMENT 'When the client last received a head event for this block from its beacon node (event_date_time of the head table)' CODEC(ZSTD(1)),
    `seen_date_times` SimpleAggregateFunction(groupUniqArrayArray, Array(DateTime64(3))) COMMENT 'Every distinct time the client received a head event for this block, unordered. Its length is the number of head events: above 1 when the observer returned to the block after another head, or its beacon node sent the block again with a changed field such as execution_optimistic. Replayed inserts of the same event add nothing' CODEC(ZSTD(1)),
    `meta_client_name` LowCardinality(String) COMMENT 'Name of the client that generated the event',
    `meta_client_implementation` SimpleAggregateFunction(anyLast, LowCardinality(String)) COMMENT 'Implementation of the client that generated the event',
    `meta_client_version` SimpleAggregateFunction(anyLast, LowCardinality(String)) COMMENT 'Version of the client that generated the event. Xatu sentry and Contributoor releases that drop a head event repeated within seven minutes do not report a return to an earlier head',
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedAggregatingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}')
PARTITION BY (meta_network_name, toYYYYMM(slot_start_date_time))
ORDER BY (meta_network_name, slot_start_date_time, meta_client_name, block)
COMMENT 'Every time each observer received a head event for a block, with the first and last, filled from beacon_api_eth_v1_events_head.';

CREATE TABLE IF NOT EXISTS beacon_api_eth_v1_events_head_observation ON CLUSTER '{cluster}'
AS beacon_api_eth_v1_events_head_observation_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'beacon_api_eth_v1_events_head_observation_local', rand())
COMMENT 'Head observation history: every time each observer received a head event for a block, with the first and last. Unlike beacon_api_eth_v1_events_head, it keeps the original time when an observer leaves a head and returns to it. Rows land on the shard the head table chose, and rows for one observer and block can be split across parts and shards until merged, so read with GROUP BY meta_network_name, slot_start_date_time, meta_client_name, block and min(first_seen_date_time), max(last_seen_date_time), groupUniqArrayArray(seen_date_times), whose length is the number of head events. Filled by a materialized view on inserts into the head table, starting when the view was created. Partition: monthly by `slot_start_date_time`.';

CREATE MATERIALIZED VIEW IF NOT EXISTS beacon_api_eth_v1_events_head_observation_mv_local ON CLUSTER '{cluster}'
TO beacon_api_eth_v1_events_head_observation_local
AS SELECT
    any(slot) AS slot,
    slot_start_date_time,
    any(epoch) AS epoch,
    any(epoch_start_date_time) AS epoch_start_date_time,
    block,
    min(event_date_time) AS first_seen_date_time,
    max(event_date_time) AS last_seen_date_time,
    groupUniqArray(event_date_time) AS seen_date_times,
    meta_client_name,
    anyLast(meta_client_implementation) AS meta_client_implementation,
    anyLast(meta_client_version) AS meta_client_version,
    meta_network_name
FROM beacon_api_eth_v1_events_head_local
GROUP BY
    meta_network_name,
    slot_start_date_time,
    meta_client_name,
    block;
