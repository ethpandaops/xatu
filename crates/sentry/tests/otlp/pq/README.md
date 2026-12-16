## Wire 0.4 fixtures

`examples-04.json` and `conformance-duty-04.json` are from
`ethDreamer/pq-measurement-spec` commit
`3b9eb6b7702b2ada8410d137831d7e8492049391`.

`lighthouse-04.json` contains 77 canonical records reconstructed from actual SDK
OTLP log requests in Lighthouse commit
`5a37d8b9d889f722406656d0b22ff988846b5ba7`. It includes publication offsets of
-1, 0 and +1 nanosecond and an abandonment cutoff distinct from the nominal target.
The sibling CL fixture contains 32 records captured by the same test.

Wire 0.6 examples and the shape, metadata and duty conformance fixtures are copied from the published [measurement spec](https://github.com/ethDreamer/pq-measurement-spec/tree/2644078e0afb5e9f3d5de3f77cbd3767ea3882a4/tests/fixtures/pq). The receiver tests also mutate examples to check native reference types, terminal outcomes, effective policy and microsecond offset bounds.

`wap-06.json` is the output of `wap_examples` from [registry 0.17.0](https://github.com/ethDreamer/pq-measurement-spec/blob/d3bbf2faba26687e9b56cf842416b4a1d21cb8f3/tools/validate_wap.py) applied to that revision's PQ examples.

`wap-acceleration-06.json` contains the context, baseline, complete and stalled records from [registry 0.18.0](https://github.com/ethDreamer/pq-measurement-spec/blob/14783f80904b0f84fbfc8122d05cd37b739755cc/tools/validate_wap_acceleration.py) using `wap_acceleration_examples(wap_examples(examples))`.

`wap-acceleration-cases-06.json` holds every record the registry 0.18.0 reference checker `validate_wap_acceleration` verifies, split by its verdict: 16 it accepts under `valid` and 39 it rejects under `invalid`. Its rejections include ordering of eligibility, activation and end against closure and readiness, the eligibility and activation snapshots against retention, bits and vector entries for pieces never admitted, missing markers and extra fields.
