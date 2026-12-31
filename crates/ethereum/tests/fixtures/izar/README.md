# Izar SSZ fixtures

A random Izar block, execution payload envelope and beacon state from the consensus-specs pyspec at `3da78e0f` (v1.7.5 with
the Orbit measurements preset), made by `generate.py`. Every execution request list is non-empty.

- `<name>.ssz_snappy`: the snappy-compressed SSZ serialization.
- `<name>.api.json`: the same value in the beacon API's JSON form, except for the state, whose JSON is 6 MB.
- `<name>.roots.json`: the spec's `hash_tree_root` of the value's parts.
