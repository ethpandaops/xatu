Fixtures copied unchanged from https://github.com/ethDreamer/pq-measurement-spec at commit 7b06ade (eth.telemetry/0.3). Lighthouse vendors the same files in common/pq_measurement/tests/fixtures.

## Wire 0.4 fixtures

`examples-04.json` and `conformance-duty-04.json` are from
`ethDreamer/pq-measurement-spec` commit
`3b9eb6b7702b2ada8410d137831d7e8492049391`. The original 0.3 fixtures remain unchanged.

`lighthouse-04.json` contains 77 canonical records reconstructed from actual SDK
OTLP log requests in Lighthouse commit
`5a37d8b9d889f722406656d0b22ff988846b5ba7`. It includes publication offsets of
-1, 0 and +1 nanosecond and an abandonment cutoff distinct from the nominal target.
The sibling CL fixture contains 32 records captured by the same test.
