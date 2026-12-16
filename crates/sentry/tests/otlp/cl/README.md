`lighthouse-traffic-context.json` holds the `eth.cl.traffic_context` records of `lighthouse-bandwidth.json` and `lighthouse-partial.json` from ethpandaops/xatu#1008, without the bucket, clock anchor and legacy aggregate fields that the spec drops now that traffic counts are OTLP metrics, relabeled as eth.telemetry/0.4.

The original 0.5 CL and bandwidth fixtures match the measurement spec's
`tests/fixtures/` at [efdd060](https://github.com/ethDreamer/pq-measurement-spec/tree/efdd060bd5814c10c31f2d1bef6e9a2e7fa8843c/tests/fixtures).
`cross-client-conformance-05.json` includes individual records exercised by
`check_serialized_validation`, `check_holding_store`,
`check_publication_closure`, and `validate_readiness` at that revision.
Additional decode-error records exercise unavailable timing and the independent
order of validation start and failed decode. The spec's per-record reference
checker accepts or rejects each of these records as indicated.


`bandwidth-examples-05.json` includes the optional stream and Req/Resp context
from [d1dad19](https://github.com/ethDreamer/pq-measurement-spec/blob/d1dad191fcf5c50bc1eddf3e9942eafc94163f1f/tests/fixtures/bandwidth/examples.json).

Wire 0.6 CL examples, conformance and lifecycle cases, CL readiness examples, and bandwidth examples and conformance cases are copied from the published [measurement spec](https://github.com/ethDreamer/pq-measurement-spec/tree/2644078e0afb5e9f3d5de3f77cbd3767ea3882a4/tests/fixtures).

`bandwidth-protocol-06.json` is the protocol and object fixture from
[registry 0.13.0](https://github.com/ethDreamer/pq-measurement-spec/blob/51beb1f1eec2b21ee5f71b7ff9007c5fa9963c07/tests/fixtures/bandwidth/protocol.json).

`vote-ptc-06.json` and `vote-attestation-06.json` are the two published
vote profile examples from [registry 0.16.0](https://github.com/ethDreamer/pq-measurement-spec/tree/16faded61af4ca9f8073154cb8d1a0fc7c1a4bff/tests/fixtures).
`vote-legacy-06.json` holds the first context from each corresponding fixture
in [registry 0.15.0](https://github.com/ethDreamer/pq-measurement-spec/tree/307f025eecadb1a89dd9e0cfb0ba2efb0242b904/tests/fixtures).
