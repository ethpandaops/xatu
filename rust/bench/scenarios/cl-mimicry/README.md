# cl-mimicry benchmark

`pkg/clmimicry` has no command: Hermes embeds it and calls `Processor.HandleHermesEvent` with its trace events. Both implementations are therefore driven by a harness that reads Hermes trace events from a TCP stream or file:

- Go: `rust/bench/mocks/cl-mimicry-go` (`(cd rust/bench && go build -o /tmp/bin/cl-mimicry-go ./mocks/cl-mimicry-go)`), run as `/tmp/bin/cl-mimicry-go cl-mimicry --config config.yaml`. It wires the processor exactly as the removed `pkg/clmimicry/mimicry.go` did (sinks, metrics, client meta, duties, output handler), with Hermes replaced by the input reader.
- Rust: `xatu cl-mimicry --config config.yaml`.

The config is the Go `example-cl-mimicry.yaml` schema plus one `input` section:

```yaml
input:
  type: tcp                 # tcp (listen for NDJSON streams) or file
  address: 127.0.0.1:19196  # tcp listen address
  path: corpus.ndjson       # file input
  workers: 0                # concurrent handlers (0 = one per CPU), like Hermes' concurrent callbacks
  exitAtEof: false          # file input: flush sinks and exit when exhausted
  genesisTime: 0            # wallclock overrides; default from ethereum.network
  secondsPerSlot: 12
  slotsPerEpoch: 32
  networkId: 0
  committeesFile: committees.json  # beacon API committees response, replaces the beacon node duties service
```

Like the removed `xatu cl-mimicry` command, the Rust binary also takes `--metrics-addr` (or `METRICS_ADDR`, which wins) to override `metricsAddr`, and syncs the clock drift against `ntpServer` at startup and every 5 minutes, shifting event times by it and reporting it as `meta.client.clock_drift`. The Go harness does neither (its drift is always 0), so for event diffs point `ntpServer` at an unreachable address such as `127.0.0.1:1`.

## Input format

One JSON object per line: Hermes' `TraceEvent` fields plus the Go type of its payload.

```json
{"Timestamp":"2026-12-02T06:45:15.123456789Z","Type":"HANDLE_MESSAGE","Topic":"/eth2/ba7e7c1d/beacon_block/ssz_snappy","PeerID":"16Uiu2...","PayloadType":"FuluBlock","Data":{"PeerID":"16Uiu2...","Topic":"...","Seq":"base64","MsgID":"hex","MsgSize":73058,"SSZ":"base64"}}
```

- Gossip payloads (`Phase0Block` … `GloasBlock`, `Attestation`, `AttestationElectra`, `SingleAttestation`, `SignedAggregateAttestationAndProof[Electra|Gloas]`, `BlobSidecar`, `DataColumnSidecar[Gloas]`, `ExecutionPayloadEnvelope`, `ExecutionPayloadBid`, `PayloadAttestationMessage`, `ProposerPreferences`) carry `TraceEventPayloadMetaData` plus the Prysm v7 SSZ encoding in `SSZ`.
- `map` payloads (`map[string]any`) encode each value as `["<go type>", value]` so type assertions behave as on Hermes' values: `string`, `peer.ID`, `protocol.ID`, `int`, `int64`, `uint64`, `uint32`, `float64`, `bool`, `nil`, `primitives.Slot`, `primitives.Epoch`, `time.Time`, `map`.
- `RpcMeta`, `Connection`, `Heartbeat`, `Identify` and the typed payloads (`MessagePayload`, `PartialDataColumn`, `PartialDataColumnOutcome`, `DataColumnCompleted`, `CustodyProbe`, `EngineAPINewPayload`, `EngineAPIGetBlobs`, `BeaconSynthetic*`) are the Go `encoding/json` form of the `pkg/clmimicry` structs.

`Timestamp` always comes first with a fixed 30 byte layout so the replayer can restamp events in place.

## Tools

`rust/bench/mocks/hermes-corpus` (`(cd rust/bench && go build -o /tmp/bin/hermes-corpus ./mocks/hermes-corpus)`):

- `gen -mode mainnet|production|coverage` writes a corpus (Fulu blocks, data column sidecars, single attestations, aggregates, RPC meta, deliver/duplicate messages, connections, req/resp, ...) and the matching committees file. `production` follows the trace event mix of the busiest production cl-mimicry instance (duplicates 32%, attestations, delivers, message payloads, SEND/RECV_RPC, rejects, aggregates) with IHAVEs of up to 80 ids, so each trace event derives about 11 RPC meta events. `coverage` emits every payload type and error path once.
- `replay` streams a corpus to the input at a fixed rate (idle) or as fast as it is consumed (load), restamping timestamps.
- `capture` stores the NDJSON posted by an `http` output, for diffs with `normalize.py`.

## Corpus and sharding

The scenario replays the `production` corpus (`CORPUS_MODE=mainnet` selects the older synthetic mix). `config.yaml` samples gossip handling at 100%, duplicate, deliver and reject messages at 25% and everything else, including RPC meta, at 2/512. Sharding keeps the highest sampling rate among matching patterns, so the catch-all sets the RPC meta rate. With this corpus, 10.9 derived events are filtered and 0.51 xatu events exported per trace event, close to the busiest production pod (11.1 and 0.51).

## Idle and load

- Idle: replays the corpus in real time (its slots spread over 12 s each), a mainnet-like trickle.
- Load: replays the corpus as fast as the component consumes it (or at `load.sh <seconds> <rate>` trace events/s), then reports trace events consumed/s (TCP back-pressure paces the replayer) and xatu events emitted/s. Input faster than the http output drains it overflows the async output queue; `dropped` (decorated events produced minus events the sink received) counts those events, since the drop counter counts one per rejected write.
