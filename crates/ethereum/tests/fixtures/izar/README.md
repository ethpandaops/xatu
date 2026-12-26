# Izar SSZ fixtures

A random Izar block and execution payload envelope from the consensus-specs pyspec at `v1.7.3`, with the
mainnet preset, made by `generate.py`. Every execution request list is non-empty.

- `<name>.ssz_snappy`: the snappy-compressed SSZ serialization.
- `<name>.api.json`: the same value in the beacon API's JSON form.
- `<name>.roots.json`: the spec's `hash_tree_root` of the value's parts.
