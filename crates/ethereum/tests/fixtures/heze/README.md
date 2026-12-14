# Heze SSZ fixtures

Random Heze containers from the consensus-specs pyspec at commit
[`02c6914d`](https://github.com/ethereum/consensus-specs/tree/02c6914d339734be9aacc6c1cb627970b27c4cd4),
the spec hegota-devnet-0 targets, with the mainnet preset. `generate.py` makes them the way the
`ssz_static` reference-test generator does (`random_value.get_random_ssz_object`, `encode.encode`,
`serialize`, `hash_tree_root`), and makes every request list xatu reads non-empty.

- `<name>.ssz_snappy`: the snappy-compressed SSZ serialization.
- `<name>.json`: the spec's `hash_tree_root`, the SSZ length and the value as the spec encodes it
  (for `beacon_state`, only the fields xatu reads).
- `<name>.api.json`: the same value in the beacon API's JSON form, with integers as strings.

Regenerate from a consensus-specs checkout at that commit after `make build`:

```sh
PYTHONPATH=. uv run python /path/to/xatu/crates/ethereum/tests/fixtures/heze/generate.py /path/to/out
```

`lodestar/` holds a Heze block (slot 81) and its execution payload envelope as Lodestar's
`hegota-devnet-0` image (`5faf3f5`) serves them, from a local `lodestar dev` chain (mainnet preset,
mock execution engine, Gloas at epoch 1 and Heze at epoch 2), with `block_root.txt` from its
`/eth/v1/beacon/headers/81`.
