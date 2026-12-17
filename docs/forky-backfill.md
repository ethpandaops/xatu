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

The backfill reads every frame under Forky's `frames/` prefix once and exits. It logs `Finished prefix` for each prefix of the frame IDs it has read, and `Forky backfill stopped` with the totals and the prefixes left unfinished. A frame it cannot read is logged as `Failed to read frame`, leaves its prefix unfinished and makes the run exit with an error naming those prefixes, so they can be run again on their own.

Each frame keeps what Forky took from the sentry's event: the node is the client name, the fetch time is the snapshot timestamp and the wall clock slot is the request slot. Frames Forky polled from a beacon node itself carry Forky's name for that node instead. The consensus client comes from the frame, or from its `consensus_client_implementation` label in frames written before October 2023, and its version from the `consensus_client_version` label older frames carry. `meta_client_implementation` is `forky-backfill`, and `request_duration_ms` is NULL unless the frame has a `fetch_request_duration_ms` label.

A reorg is stored by Forky as two frames. The frame from before the reorg is skipped, as the sentry took it from its previous dump, which has its own frame. The frame from after the reorg becomes a reorg event with the slot, depth and old and new head blocks from its labels.

A frame and the live event it came from write the same row key, so re-running a prefix or overlapping live data replaces rows instead of adding them. The newer write wins, so `to` is required: set it to when live events started reaching the table, so backfilled rows never replace live rows and their client and geo columns. Frames whose upload time is more than 10 minutes outside `from` and `to` are skipped without being downloaded.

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
| prefixes | array<string> | 256 two-character hex prefixes | Leading characters of the frame IDs to read. To resume a run, list the prefixes it reported unfinished |
| from | string | | Only frames fetched at or after this RFC 3339 time |
| to | string | | Required. Only frames fetched before this RFC 3339 time |
| prefixConcurrency | int | `4` | Prefixes read at once |
| objectConcurrency | int | `32` | Frames fetched at once per prefix |
| outputs | array<object> | | Outputs, as for the other components. Events are shipped synchronously, in batches of about 200,000 fork choice nodes |
