The binary requests are protobuf OTLP ExportLogsServiceRequests encoded by
[the registry 0.19.0 reference encoder](https://github.com/ethDreamer/pq-measurement-spec/blob/fbd01887e8869c4a4c8415082b25b15324648a5e/tools/otlp.py)
from that revision's Orbit fixtures. `examples.pb` contains all 26 example
records, including the two related CL events.

`invalid.pb` contains the 23 wire 0.6 Orbit records produced by applying
`conformance.json` mutations that fail the schema or the reference checker's
single-record rules. The integration test constructs the unsupported-version
case directly. Cross-record checks in the reference validator depend on
correlating observations that can arrive independently.

`lighthouse.pb` contains the original resource logs from the 13 Lighthouse
exporter requests captured by `global_hook_lifecycles_export_real_canonical_records`
in `eth_telemetry`. Each request contains the same repeated protobuf field,
so the request bytes are concatenated without re-encoding. Capture the
requests by setting `ETH_TELEMETRY_ORBIT_CAPTURE_DIR` when running the test.
The fixture exercises eight Orbit records across the five event types and
56 CL records.
