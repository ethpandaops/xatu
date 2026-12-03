# discovery scenario

Benchmarks `xatu discovery` (Go and Rust) against a local devp2p network and the Go server as coordinator.

- `up.sh` builds and starts, with pidfiles and logs under `/tmp/bench/discovery/`:
  - the Go server (`/tmp/bin/xatu-go server`, `coordinator.yaml`) with the coordinator service and Postgres persistence on `127.0.0.1:27180` (metrics `:27190`);
  - the bench sink on `127.0.0.1:27154` (consensus status events, `NODE_RECORD_CONSENSUS`);
  - network A (`rust/bench/mocks/discv-net`, 300 nodes on `127.77.x.y:30303`): the idle network. Half the nodes are execution nodes (discv4 + discv5, `eth` ENR entry; 30 answer RLPx `Hello` and eth `Status` 68/69), half are consensus nodes (discv5 only, `eth2`/`attnets`/`syncnets`; 30 answer libp2p `status`/`metadata`). It also serves a mock beacon API on `127.0.0.1:27152` that `p2p.ethereum.beaconNodeAddress` points at. Its first four node records are deterministic and pinned in `config.yaml` (`discv-net -n 300 -seed 1 -print-boot`).
  - network B (1000 nodes on `127.78.x.y`, 100 RLPx, 40 libp2p): an island nobody can reach yet.
  - Before starting, `up.sh` deletes the `node_record*` rows of `127.76.0.0/14` (`reset.sql`), which only this scenario uses.
- `ready.sh`: the component has handed its first node record to the coordinator client (`xatu_discovery_discovered_node_records_total` exists).
- `idle.sh`: no churn. Network A is fully crawled within seconds, so idle is the steady state of re-crawling a known network and re-dialling stalled records.
- `load.sh <seconds>`: bridges network B into network A (each B node pings four A nodes, so A nodes start returning B nodes in `NODES`/`Neighbours`) and restarts `CHURN_RATE` (default 10) B nodes per second with fresh identities, oldest first. At 25/s the mock alone needs about 3.7 of 4 cores while the island is being bridged, so the default stays at 10/s (about 2.5 cores). Throughput is new `node_record` rows plus new `node_record_execution` and `node_record_consensus` rows during the window, read from Postgres; latency is omitted.
- `load.sh <seconds> <rate>` (used by `limit.py`): bridges network B once (then waits `BRIDGE_SETTLE`, default 20 s), restarts `<rate>` B nodes per second with fresh identities, oldest first, so each identity lives `NET_B_NODES / rate` seconds, stops churn, and waits `FIND_GRACE` (default 30 s). It asks the mock which identities it created (`GET /created?since=&until=`) and looks up their node IDs in `node_record`. `found_ratio` is found ÷ created, `throughput_eps` is `rate × found_ratio`, and `latency_ms` is the time from identity creation to the record reaching the coordinator. It also reports every new `node_record` row, the component's discovered and dialed record rates (from its metrics), and status checks (new execution and consensus status rows) per second.
- `down.sh` stops everything `up.sh` started.

Memory: each geth discovery node costs about 0.3 MB of heap, so the two networks use roughly 600 MB RSS together. Network B's size is `NET_B_NODES` (default 1000).

Mock CPU: a restarted node runs geth's initial table refresh (several discv4/discv5 lookups), so churn costs the mock about 1.5 cores at 16 to 32 restarts/s and 3 cores at 64/s; on a 4-core machine 64/s is the highest usable rate, and above about 60/s the mock cannot restart nodes as fast as requested (`mock_rotations_per_s`).
