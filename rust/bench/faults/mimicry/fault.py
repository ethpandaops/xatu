#!/usr/bin/env python3
"""Runs one mimicry fault scenario against one binary and prints a JSON result line.

usage: fault.py <binary> <scenario> [--rate N] [--secs N] [--at N] [--outage N] [--overlap N]

Scenarios:
  baseline            no fault
  disconnect          drop peer 0's connection (devp2p Disconnect) at --at
  disconnect-all      drop every peer's connection at --at
  disconnect-request  drop peer 0's connection on its next GetPooledTransactions after --at
  sink-refuse         the http sink refuses connections for --outage seconds from --at
  sink-fail           the http sink answers 503 for --outage seconds from --at
  sink-hang           the http sink holds requests unanswered for --outage seconds from --at
  sink-slow           the http sink answers every request after --delay for the whole run
  sigterm             SIGTERM at --at while the mock keeps announcing; SIGKILL after --grace
  sigkill             SIGKILL at --at, restart at once, keep announcing
  coordinator-down    xatu coordinator mode; the coordinator server stops for --outage seconds from --at and every
                      peer connection drops 1s later, so peers reconnect and report status while it is down
  coordinator-hang    as coordinator-down, but the coordinator server is SIGSTOPped (accepts, never answers)

Every transaction in the mock pool is unique, so a transaction hash identifies one event exactly.
The fault fires at --at plus a random 0 to --jitter seconds, so it does not hit the same phase of
mimicry's 1s fetch batches in every run.
"""

import argparse
import json
import os
import random
import signal
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "../../../.."))
sys.path.insert(0, os.path.join(HERE, "../keysink"))
import harness as h  # noqa: E402

RUN = "/tmp/faults/mimicry"
MOCK_CONTROL = "127.0.0.1:18646"
SINK = "127.0.0.1:18690"
SINK_CONTROL = "127.0.0.1:18691"
METRICS = "127.0.0.1:19290"
COORD = "127.0.0.1:18680"
COORD_METRICS = "127.0.0.1:19680"
PEERS = 4
PORT = 30601
TX_KEY = "meta.client.MEMPOOL_TRANSACTION_V2.hash"
SEED_FORK_ID = "fa017001"

CONFIG = """logging: {log}
metricsAddr: {metrics}
name: fault-mimicry
labels:
  bench: mimicry-faults
ntpServer: 127.0.0.1:1
captureDelay: 0s
ethereum:
  transactionBatchSize: 10
  blobTransactionBatchSize: 1
coordinator:
{coordinator}
outputs:
  - name: fault-sink
    type: http
    config:
      address: http://{sink}/events
      maxQueueSize: {queue}
      batchTimeout: 1s
      exportTimeout: {export_timeout}
      maxExportBatchSize: 512
      compression: none
"""

SERVER = """logging: info
addr: "{coord}"
metricsAddr: "{metrics}"
ntpServer: 127.0.0.1:1
persistence:
  enabled: true
  driverName: postgres
  connectionString: postgres://user:password@localhost:5432/xatu?sslmode=disable
store:
  type: memory
geoip:
  enabled: false
services:
  coordinator:
    enabled: true
  eventIngester:
    enabled: false
"""


def enodes():
    out = subprocess.run([f"{h.BIN}/el-peer-mock", "-print-enodes", "-peers", str(PEERS), "-port", str(PORT)],
                         check=True, capture_output=True, text=True).stdout.split()
    return out


def static_coordinator():
    lines = ["  type: static", "  config:", "    retryInterval: 2s", "    nodeRecords:"]
    lines += [f"      - {e}" for e in enodes()]
    return "\n".join(lines)


def xatu_coordinator():
    return "\n".join([
        "  type: xatu",
        "  config:",
        f"    address: {COORD}",
        "    tls: false",
        "    maxPeers: 10",
        "    networkIds: [1]",
        f"    forkIdHashes: [0x{SEED_FORK_ID}]",
        "    capabilities: [eth/68]",
    ])


def psql(sql):
    subprocess.run(["docker", "exec", "-i", "xatu-postgres", "psql", "-q", "-U", "user", "-d", "xatu", "-c", sql],
                   check=True, capture_output=True)


def seed_coordinator():
    psql("DELETE FROM node_record_activity WHERE enr LIKE 'enode://%@127.0.0.1:306%'; "
         "DELETE FROM node_record_execution WHERE enr LIKE 'enode://%@127.0.0.1:306%'; "
         "DELETE FROM node_record WHERE enr LIKE 'enode://%@127.0.0.1:306%';")
    values = ",".join(f"('{e}', 'v4')" for e in enodes())
    psql(f"INSERT INTO node_record (enr, id) VALUES {values}")
    values = ",".join(f"('{e}', 'Geth/v1', 'eth/68,eth/69,eth/70', '68', '1', '\\x{SEED_FORK_ID}')"
                      for e in enodes())
    psql("INSERT INTO node_record_execution (enr, name, capabilities, protocol_version, network_id, fork_id_hash) "
         f"VALUES {values}")


def mock_stats():
    return h.get_json(f"http://{MOCK_CONTROL}/stats")


def mock_txs(which):
    return set(h.http("GET", f"http://{MOCK_CONTROL}/txs?set={which}", 60).decode().split())


def set_rate(tps):
    h.http("POST", f"http://{MOCK_CONTROL}/rate?tps={tps}")


def processor_counts(samples):
    out = {}
    for kind in ("dropped", "failed", "exported"):
        prefix = f"xatu_processor_items_{kind}_total"
        out[f"sink_{kind}"] = h.metric_sum(samples, prefix, "output_http")
        out[f"fetch_{kind}"] = h.metric_sum(samples, prefix, "mimicry_execution")
    return out


def start_mimicry(binary, config, tag):
    return h.Proc([binary, "mimicry", "--config", config], os.path.join(RUN, f"mimicry-{tag}.log"))


def connected(n):
    return mock_stats()["peers_ready"] >= n


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("binary")
    ap.add_argument("scenario")
    ap.add_argument("--rate", type=float, default=2000)
    ap.add_argument("--secs", type=float, default=30)
    ap.add_argument("--at", type=float, default=10)
    ap.add_argument("--outage", type=float, default=20)
    ap.add_argument("--delay", default="2s")
    ap.add_argument("--overlap", type=int, default=2)
    ap.add_argument("--grace", type=float, default=30)
    ap.add_argument("--queue", type=int, default=200000)
    ap.add_argument("--export-timeout", default="30s")
    ap.add_argument("--pool", type=int, default=300000)
    ap.add_argument("--tag", default="")
    ap.add_argument("--log", default="info")
    ap.add_argument("--jitter", type=float, default=1.2)
    a = ap.parse_args()

    os.makedirs(RUN, exist_ok=True)
    h.build(REPO, "./rust/bench/mocks/el-peer", f"{h.BIN}/el-peer-mock")
    h.build(REPO, "./rust/bench/faults/keysink", f"{h.BIN}/keysink")

    xatu_mode = a.scenario.startswith("coordinator")
    config = os.path.join(RUN, "config.yaml")
    with open(config, "w") as f:
        f.write(CONFIG.format(log=a.log, metrics=METRICS, sink=SINK, queue=a.queue, export_timeout=a.export_timeout,
                              coordinator=xatu_coordinator() if xatu_mode else static_coordinator()))

    mock = h.Proc([f"{h.BIN}/el-peer-mock", "-peers", str(PEERS), "-port", str(PORT), "-overlap", str(a.overlap),
                   "-control", MOCK_CONTROL, "-txs", str(a.pool), "-blobs", "300", "-cache", "/tmp/bench/mimicry",
                   "-rate", "0"], os.path.join(RUN, "mock.log"))
    sink = h.KeySink(RUN, SINK, SINK_CONTROL, TX_KEY)
    coord = None
    procs = []
    result = {"component": "mimicry", "scenario": a.scenario, "impl": os.path.basename(a.binary), "tag": a.tag,
              "rate": a.rate, "secs": a.secs}
    try:
        if not h.wait_for(lambda: mock_stats() is not None, 600, 1):
            raise RuntimeError("mock did not start")
        if xatu_mode:
            seed_coordinator()
            server_cfg = os.path.join(RUN, "server.yaml")
            with open(server_cfg, "w") as f:
                f.write(SERVER.format(coord=COORD, metrics=COORD_METRICS))
            coord = h.Proc([f"{h.BIN}/xatu-go", "server", "--config", server_cfg], os.path.join(RUN, "server.log"))
            if not h.wait_for(lambda: h.port_open(COORD), 30):
                raise RuntimeError("coordinator server did not start")

        mim = start_mimicry(a.binary, config, "0")
        procs.append(mim)
        if not h.wait_for(lambda: connected(PEERS), 60):
            raise RuntimeError("mimicry did not connect to every mock peer")
        time.sleep(2)
        h.http("POST", f"http://{SINK_CONTROL}/reset")

        if a.scenario == "sink-slow":
            sink.mode("delay", delay=a.delay)

        set_rate(a.rate)
        start = time.time()
        fault_end = None
        at_signal = None
        shutdown = {}
        offset = a.at + random.uniform(0, a.jitter)
        result["fault_at_s"] = round(offset, 3)
        time.sleep(offset)
        fault_ns = time.time_ns()

        s = a.scenario
        if s.startswith("disconnect"):
            which = "all" if s == "disconnect-all" else "0"
            on = "request" if s == "disconnect-request" else "now"
            h.http("POST", f"http://{MOCK_CONTROL}/disconnect?peer={which}&on={on}")
            h.wait_for(lambda: not connected(PEERS), 10, 0.05)
            down_at = time.time()
            back = h.wait_for(lambda: connected(PEERS), 60, 0.05)
            result["reconnect_s"] = round(time.time() - down_at, 2) if back else None
        elif s in ("sink-refuse", "sink-fail", "sink-hang"):
            sink.mode(s.split("-")[1])
            fault_end = time.time() + a.outage
        elif s == "sigterm":
            pre = h.metrics(f"http://{METRICS}/metrics")
            result.update({f"pre_{k}": v for k, v in processor_counts(pre).items()})
            at_signal = mock_txs("wire")
            code, took = h.terminate(mim, a.grace)
            shutdown = {"exit_code": code, "shutdown_s": took, "sigkilled": code is None}
        elif s == "sigkill":
            pre = h.metrics(f"http://{METRICS}/metrics")
            result.update({f"pre_{k}": v for k, v in processor_counts(pre).items()})
            at_signal = mock_txs("wire")
            mim.kill()
            restarted = time.time()
            mim = start_mimicry(a.binary, config, "1")
            procs.append(mim)
            back = h.wait_for(lambda: h.metrics(f"http://{METRICS}/metrics") and connected(PEERS), 60, 0.05)
            result["restart_s"] = round(time.time() - restarted, 2) if back else None
        elif s in ("coordinator-down", "coordinator-hang"):
            if s == "coordinator-down":
                coord.stop()
            else:
                coord.signal(signal.SIGSTOP)
            fault_end = time.time() + a.outage
            time.sleep(1)
            h.http("POST", f"http://{MOCK_CONTROL}/disconnect?peer=all&on=now")
            h.wait_for(lambda: not connected(PEERS), 10, 0.05)
            down_at = time.time()
            if h.wait_for(lambda: connected(PEERS), max(0, fault_end - time.time()), 0.05):
                result["reconnect_s"] = round(time.time() - down_at, 2)
        elif s not in ("baseline", "sink-slow"):
            raise SystemExit(f"unknown scenario {s}")

        if fault_end:
            time.sleep(max(0, fault_end - time.time()))
            if s.startswith("sink"):
                sink.mode("ok")
            elif s == "coordinator-down":
                coord = h.Proc([f"{h.BIN}/xatu-go", "server", "--config", os.path.join(RUN, "server.yaml")],
                               os.path.join(RUN, "server-1.log"))
            elif s == "coordinator-hang":
                coord.signal(signal.SIGCONT)
            if s.startswith("coordinator") and "reconnect_s" not in result:
                back = h.wait_for(lambda: connected(PEERS), 60, 0.05)
                result["reconnect_s"] = round(time.time() - down_at, 2) if back else None

        time.sleep(max(0, start + a.secs - time.time()))
        set_rate(0)
        announce_end = time.time()

        if s != "sigterm":
            sink.settle(quiet=5, timeout=120)
            post = h.metrics(f"http://{METRICS}/metrics")
            result.update(processor_counts(post))
            code, took = h.terminate(mim, a.grace)
            shutdown = {"exit_code": code, "shutdown_s": took, "sigkilled": code is None}
            sink.settle(quiet=2, timeout=30)
        else:
            sink.settle(quiet=3, timeout=60)

        wire = mock_txs("wire")
        served = mock_txs("served") & wire
        keys = sink.keys()
        delivered = set(keys) & wire
        st = sink.stats()
        result.update(shutdown)
        result.update({
            "announced": len(wire),
            "fetched": len(served),
            "delivered": len(delivered),
            "lost": len(wire - delivered),
            "lost_after_fetch": len(served - delivered),
            "duplicated": sum(n - 1 for n in keys.values()),
            "foreign": len(set(keys) - wire),
            "sink_requests": st["requests"],
            "sink_rejected": st["rejected"],
            "sink_aborted": st["aborted"],
            "mock_ann_dropped": mock_stats()["ann_dropped"],
            "fetch_delay_ms": h.get_json(f"http://{MOCK_CONTROL}/fetch-delay"),
            "announce_s": round(announce_end - start, 1),
        })
        lost = wire - delivered
        if lost:
            ages = sorted((fault_ns - int(line.split("\t")[1])) / 1e6
                          for line in h.http("GET", f"http://{MOCK_CONTROL}/txs?set=wire&times=1", 60).decode().split("\n")
                          if line and line.split("\t")[0] in lost)
            result["lost_age_at_fault_ms"] = {q: round(ages[int(q / 100 * (len(ages) - 1))]) for q in (0, 50, 100)}
        if at_signal is not None:
            result["announced_before_signal"] = len(at_signal)
            result["lost_before_signal"] = len(at_signal - delivered)
    finally:
        for p in procs:
            if p.alive():
                p.kill()
        if coord:
            coord.signal(signal.SIGCONT)
            coord.stop()
        sink.stop()
        mock.stop()
    print(json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
