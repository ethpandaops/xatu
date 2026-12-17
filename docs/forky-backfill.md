# Forky backfill

Writes the fork choice dumps [Forky](https://github.com/ethpandaops/forky) has stored to the outputs, as the same `BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_V2` and `BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_REORG_V2` events sentries send. With a `clickhouse` output, each dump becomes one row of `beacon_api_eth_v1_debug_fork_choice_summary`, the table live events fill.

## Usage

```bash
Usage:
  xatu forky-backfill [flags]

Flags:
      --config string   config file (default "forky-backfill.yaml")
  -h, --help            help for forky-backfill
```

The backfill reads every frame under Forky's `frames/` prefix once and exits. It logs `Finished prefix` for each prefix of the frame IDs it has read, and `Forky backfill stopped` with the totals and the prefixes left unfinished. A frame it cannot fetch is logged as `Failed to read frame`, leaves its prefix unfinished and makes the run exit with an error naming those prefixes, so they can be run again on their own. A frame it fetches but cannot decode is logged as `Failed to decode frame` with its key and counted as `undecodable`: its prefix still finishes, and the run exits with an error so the frames get looked at.

Each frame keeps what Forky took from the sentry's event: the node is the client name, the fetch time is the snapshot timestamp and the wall clock slot is the request slot. Frames Forky polled from a beacon node itself carry Forky's name for that node instead. The consensus client comes from the frame, or from its `consensus_client_implementation` label in frames written before October 2023, and its version from the `consensus_client_version` label older frames carry. `meta_client_implementation` is `forky-backfill`, and `request_duration_ms` is NULL unless the frame has a `fetch_request_duration_ms` label.

Forky keeps one node per block for dumps without payload statuses, so a backfilled row's `node_count` can be lower than the live row of the same dump for a Gloas dump the sentry fetched from the v1 endpoint.

A reorg is stored by Forky as two frames. The frame from before the reorg is skipped, as the sentry took it from its previous dump, which has its own frame. The frame from after the reorg becomes a reorg event with the slot, depth and old and new head blocks from its labels. Reorg frames written before 19 April 2023 do not say which side they hold, so both are skipped. Labels from before 11 April 2023 have no `=` between name and value, which the decoder reads too.

A frame and the live event it came from write the same row key, so re-running a prefix or overlapping live data replaces rows instead of adding them. `to` is required and bounds the backfill to before the live rows; the copy below also keeps live rows ahead of backfilled ones. Frames whose upload time is more than 10 minutes outside `from` and `to` are skipped without being downloaded.

The backfill sends at most `maxRequestsPerSecond` S3 requests, lists and gets together. A listing whose next page does not start after the previous page's last key, repeats its page token, or returns 10 empty pages in a row stops the run with `listing ... did not advance`, instead of reading the same page again.

## Running against Forky's bucket

Forky's bucket is shared with the live Forky, which writes three frames per slot per node and serves its API from it. DigitalOcean Spaces allows 800 requests per second per bucket and asks for a support ticket before sustained rates above about 150, so keep `maxRequestsPerSecond` at its default of 100 or lower. The backfill only lists and gets, so give it a read-only key.

The upload-time filter assumes each frame's S3 `LastModified` is within minutes of its fetch time, as when Forky wrote it. If the bucket was ever copied, a windowed run skips every frame, which the next checks catch.

Before the full run:

1. Run one prefix, such as `prefixes: ["00"]`, which covers 16 of the default three-character prefixes, with a `stdout` output and a `from`/`to` window of one recent hour. The run lists the whole prefix but fetches only that hour's frames. Check that `Forky backfill stopped` reports more than 1,000 `frames`, which proves the bucket's listing pages past its first 1,000 keys, and some `written`.
2. Run the same prefix with a one-day window in each older frame format: 2023-05, 2023-11 and 2024-06. A decode error shows up here instead of marking every prefix unfinished in the full run.

A run fails when it lists no frames or writes none. `written` counts the events handed to the outputs: the ClickHouse output drops a dump the route rejects, logging `clickhouse flush produced invalid events that could not be flattened — dropping`, and the run does not count it as a failure. Look for that line, and compare `written` with the rows in the scratch table.

Mainnet's bucket holds about 400 million frames: Forky has stored 280,000 to 320,000 a day since April 2023. Step 1's `frames` count times 256, divided by `maxRequestsPerSecond`, gives the full run's length in seconds; the full run lists every prefix too, at one request per 1,000 frames. Plan the scratch host's disk for the rows: on synthetic data the table took about 33 bytes a row compressed.

To resume a run that stopped without its final log line, as after being killed, run the prefixes that have no `Finished prefix` line. Rerunning a finished prefix rewrites the same rows. A run stops all its prefixes on the first failed list or output write, and resumes a whole prefix at a time, which is why the default prefixes are the 4,096 three-character ones, `000` to `fff`.

## Writing through a scratch table

Frame IDs are random, so each batch holds rows from every month since 2023, and writing batches straight to the replicated table makes a part per month per batch on every replica. Write to a non-replicated copy of the table on one ClickHouse host instead, then copy it over a month at a time:

```sql
CREATE DATABASE IF NOT EXISTS forky_backfill;

CREATE TABLE forky_backfill.beacon_api_eth_v1_debug_fork_choice_summary
AS default.beacon_api_eth_v1_debug_fork_choice_summary_local
ENGINE = ReplacingMergeTree(updated_date_time)
ORDER BY (meta_network_name, wallclock_slot_start_date_time, meta_client_name, event_date_time, trigger);
```

The copy has no partitions, so each batch makes one part. Point the `clickhouse` output's `dsn` at that host's `forky_backfill` database, not at a load balancer, and set `failOnMissingTables: false`, as the database holds only this table. The writer then warns once for each other route table at start.

Set `to` from the data, not from the deploy time: the live consumoor drops fork choice events until it runs an image with this route, so take `min(event_date_time)` of live rows from Forky's nodes, those whose `meta_client_implementation` is not `forky-backfill`.

When the backfill has finished, copy each month:

```sql
INSERT INTO default.beacon_api_eth_v1_debug_fork_choice_summary
SELECT * REPLACE (toDateTime(event_date_time) - 60 AS updated_date_time)
FROM forky_backfill.beacon_api_eth_v1_debug_fork_choice_summary FINAL
WHERE toYYYYMM(wallclock_slot_start_date_time) = 202304
SETTINGS distributed_foreground_insert = 1;
```

Setting `updated_date_time` a minute before the dump keeps every live row of the same dump, whose version is its insert time, ahead of the copy. `distributed_foreground_insert` makes the statement return once every shard holds the rows. Before dropping the scratch table, compare each month's `count()` from the scratch table with `FINAL` against the same month in `default.beacon_api_eth_v1_debug_fork_choice_summary FINAL WHERE meta_client_implementation = 'forky-backfill'`. Copying a month again is safe.

After live rows start, check that one live row and its Forky frame share `event_date_time`. If they differ, a backfilled dump and its live row are two rows rather than one, and `to` has to be exact.

## Rolling back

Stop the live rows with config: add `BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_V2` and `BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_REORG_V2` to `disabledEvents` on every consumoor that writes the table, the public one included, as it subscribes to these topics too. Roll back images if needed, but keep the migrator on a ref that has the migration: golang-migrate and `xatu migrate` refuse to run from a ref that lacks the database's current version. Keep the table. Never run the table's down migration once the backfill has been copied: it drops both tables on every replica, and the history can only be rebuilt by reading the bucket again.

## Configuration

An example file can be found [here](../example_forky_backfill.yaml). Values can be read from environment variables with `${VAR}`, see [Environment variables in config files](../README.md#environment-variables-in-config-files).

| Name | Type | Default | Description |
| --- | --- | --- | --- |
| logging | string | `info` | Log level |
| network | string | | Network the frames belong to, such as `mainnet` |
| store.endpoint | string | | S3 endpoint of Forky's store. Requests use path style |
| store.region | string | | S3 region |
| store.bucket | string | | Bucket |
| store.accessKeyId | string | | Access key |
| store.secretAccessKey | string | | Secret key |
| store.keyPrefix | string | | Forky's `key_prefix`; frames are read from `<keyPrefix>/frames/` |
| prefixes | array<string> | 4,096 three-character hex prefixes | Leading characters of the frame IDs to read. To resume a run, list the prefixes it reported unfinished |
| from | string | | Only frames fetched at or after this RFC 3339 time |
| to | string | | Required. Only frames fetched before this RFC 3339 time |
| prefixConcurrency | int | `2` | Prefixes read at once |
| objectConcurrency | int | `16` | Frames fetched at once per prefix |
| maxRequestsPerSecond | int | `100` | Most S3 requests, lists and gets together, sent per second |
| outputs | array<object> | | Outputs, as for the other components. Events are shipped synchronously, in batches of about 200,000 fork choice nodes |
