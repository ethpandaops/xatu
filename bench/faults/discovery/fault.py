#!/usr/bin/env python3
"""Runs one discovery fault scenario against one binary and prints a JSON result line.

usage: fault.py <binary> <scenario> [--secs N] [--at N] [--outage N]

A 300-node discv4/discv5 network (rust/bench/mocks/discv-net, seed 1) is crawled with the Go server
as coordinator, backed by the compose Postgres. Every mock node has a unique node id, so the node ids
that reach node_record are an exact count of what discovery handed to the coordinator.

Scenarios:
  baseline          no fault
  coordinator-down  the coordinator server is stopped from --at for --outage seconds
  coordinator-hang  the coordinator server is SIGSTOPped from --at for --outage seconds
  sigterm           SIGTERM at --at; SIGKILL after --grace
  sigkill           SIGKILL at --at, restart at once
"""

import argparse
import json
import os
import signal
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "../../../.."))
sys.path.insert(0, os.path.join(HERE, "../keysink"))
import harness as h  # noqa: E402

RUN = "/tmp/faults/discovery"
SCENARIO = os.path.join(REPO, "rust/bench/scenarios/discovery")
COORD = "127.0.0.1:27380"
COORD_METRICS = "127.0.0.1:27390"
METRICS = "127.0.0.1:27391"
SINK = "127.0.0.1:27354"
SINK_CONTROL = "127.0.0.1:27355"
NET_CONTROL = "127.0.0.1:27353"
BEACON = "127.0.0.1:27352"
NODES = 300


def psql(sql):
    return subprocess.run(["docker", "exec", "-i", "xatu-postgres", "psql", "-U", "user", "-d", "xatu", "-tA", "-q"],
                          input=sql, check=True, capture_output=True, text=True).stdout


def configs(log):
    disc = open(os.path.join(SCENARIO, "config.yaml")).read()
    disc = disc.replace("127.0.0.1:27191", METRICS).replace("127.0.0.1:27180", COORD)
    disc = disc.replace("http://127.0.0.1:27154/v1/events", f"http://{SINK}/v1/events")
    disc = disc.replace("logging: info", f"logging: {log}").replace("http://127.0.0.1:27152", f"http://{BEACON}")
    server = open(os.path.join(SCENARIO, "coordinator.yaml")).read()
    server = server.replace("127.0.0.1:27180", COORD).replace("127.0.0.1:27190", COORD_METRICS)
    server = server.replace("ntpServer: time.google.com", "ntpServer: 127.0.0.1:1")
    paths = (os.path.join(RUN, "discovery.yaml"), os.path.join(RUN, "server.yaml"))
    for path, body in zip(paths, (disc, server)):
        with open(path, "w") as f:
            f.write(body)
    return paths


def node_ids():
    """Node ids (hex) of every mock node, from the enode/enr strings the control API returns."""
    out = subprocess.run([f"{h.BIN}/disc-nodeid"], input="\n".join(h.get_json(f"http://{NET_CONTROL}/nodes")),
                         capture_output=True, text=True, check=True).stdout
    return set(out.split())


def stored():
    rows = psql("SELECT node_id, enr FROM node_record WHERE ip4 << '127.77.0.0/16';").split()
    ids, enrs = set(), set()
    for row in rows:
        nid, enr = row.split("|", 1)
        ids.add(nid)
        enrs.add(enr)
    return ids, enrs


def counts(samples):
    return {
        "discovered_metric": h.metric_sum(samples, "xatu_discovery_discovered_node_records_total"),
        "failed_metric": h.metric_sum(samples, "xatu_processor_items_failed_total", "discovery_coordinator"),
        "dropped_metric": h.metric_sum(samples, "xatu_processor_items_dropped_total", "discovery_coordinator"),
        "exported_metric": h.metric_sum(samples, "xatu_processor_items_exported_total", "discovery_coordinator"),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("binary")
    ap.add_argument("scenario")
    ap.add_argument("--secs", type=float, default=60)
    ap.add_argument("--at", type=float, default=0)
    ap.add_argument("--outage", type=float, default=30)
    ap.add_argument("--grace", type=float, default=30)
    ap.add_argument("--log", default="info")
    ap.add_argument("--tag", default="")
    a = ap.parse_args()

    os.makedirs(RUN, exist_ok=True)
    h.build(REPO, "./rust/bench/faults/keysink", f"{h.BIN}/keysink")
    h.build(REPO, "./rust/bench/mocks/discv-net", f"{h.BIN}/discv-net")
    h.build(REPO, "./rust/bench/faults/discovery/nodeid", f"{h.BIN}/disc-nodeid")
    disc_cfg, server_cfg = configs(a.log)
    psql(open(os.path.join(SCENARIO, "reset.sql")).read())

    net = h.Proc([f"{h.BIN}/discv-net", "-n", str(NODES), "-seed", "1", "-ip-prefix", "127.77", "-rlpx", "30",
                  "-libp2p", "30", "-beacon", BEACON, "-control", NET_CONTROL, "-start-batch", "100000"],
                 os.path.join(RUN, "net.log"), env={**os.environ, "GOGC": "50"})
    sink = h.KeySink(RUN, SINK, SINK_CONTROL, "")
    server = None
    procs = []
    s = a.scenario
    result = {"component": "discovery", "scenario": s, "impl": os.path.basename(a.binary), "tag": a.tag,
              "secs": a.secs}
    try:
        if not h.wait_for(lambda: "nodes up" in open(net.log_path).read(), 300, 1):
            raise RuntimeError("discv-net did not start")
        expected = node_ids()
        server = h.Proc([f"{h.BIN}/xatu-go", "server", "--config", server_cfg], os.path.join(RUN, "server-0.log"))
        if not h.wait_for(lambda: h.port_open(COORD), 30):
            raise RuntimeError("coordinator did not start")
        time.sleep(1)

        if s in ("coordinator-down", "coordinator-hang") and a.at == 0:
            if s == "coordinator-down":
                server.stop()
            else:
                server.signal(signal.SIGSTOP)
        comp = h.Proc([a.binary, "discovery", "--config", disc_cfg], os.path.join(RUN, "discovery-0.log"))
        procs.append(comp)
        sampler = h.Sampler(f"http://{METRICS}/metrics")
        sampler.start()
        t0 = time.time()
        if a.at:
            time.sleep(a.at)
        shutdown = {}
        totals = []

        if s in ("coordinator-down", "coordinator-hang"):
            if a.at:
                if s == "coordinator-down":
                    server.stop()
                else:
                    server.signal(signal.SIGSTOP)
            time.sleep(a.outage)
            if s == "coordinator-down":
                server = h.Proc([f"{h.BIN}/xatu-go", "server", "--config", server_cfg],
                                os.path.join(RUN, "server-1.log"))
            else:
                server.signal(signal.SIGCONT)
        elif s == "sigterm":
            result["pre"] = counts(sampler.last)
            code, took = h.terminate(comp, a.grace)
            shutdown = {"exit_code": code, "shutdown_s": took, "sigkilled": code is None}
            sampler.running = False
            totals.append(counts(sampler.last))
        elif s == "sigkill":
            totals.append(counts(sampler.last))
            comp.kill()
            result["stored_at_kill"] = len(stored()[0] & expected)
            comp = h.Proc([a.binary, "discovery", "--config", disc_cfg], os.path.join(RUN, "discovery-1.log"))
            procs.append(comp)
        elif s != "baseline":
            raise SystemExit(f"unknown scenario {s}")

        if s != "sigterm":
            time.sleep(max(0, t0 + a.secs - time.time()))
            code, took = h.terminate(comp, a.grace)
            shutdown = {"exit_code": code, "shutdown_s": took, "sigkilled": code is None}
            sampler.running = False
            totals.append(counts(sampler.last))
        time.sleep(2)

        ids, enrs = stored()
        total = {k: sum(t[k] for t in totals) for k in totals[0]}
        result.update(shutdown)
        result.update(total)
        result.update({
            "nodes": len(expected),
            "stored_nodes": len(ids & expected),
            "lost_nodes": len(expected - ids),
            "stored_records": len(enrs),
            "records_not_stored": total["discovered_metric"] - len(enrs),
            "status_events_delivered": sink.stats()["unique_ids"],
        })
    finally:
        for p in procs:
            if p.alive():
                p.kill()
        if server:
            server.signal(signal.SIGCONT)
            server.stop()
        sink.stop()
        net.stop()
    print(json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
