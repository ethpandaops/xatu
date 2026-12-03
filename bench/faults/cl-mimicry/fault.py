#!/usr/bin/env python3
"""Runs one cl-mimicry fault scenario against one binary and prints a JSON result line.

usage: fault.py <binary> <scenario> [--rate N] [--secs N] [--at N] [--outage N] [--delay D]

The Go binary is the harness at rust/bench/mocks/cl-mimicry-go; the Rust one is `xatu`.
Both read Hermes trace events from TCP and write decorated events to keysink, which counts
each event id, so produced (xatu_cl_mimicry_decorated_event_total) minus delivered is exact.

Scenarios:
  baseline          no fault
  sink-refuse       the http sink refuses connections for --outage seconds from --at
  sink-fail         the http sink answers 503 for --outage seconds from --at
  sink-hang         the http sink holds requests unanswered for --outage seconds from --at
  sink-slow         every sink request takes --delay for the whole run
  sigterm           sink slow (--delay) so the output queue fills; SIGTERM at --at with the input still
                    streaming; SIGKILL after --grace
  sigkill           SIGKILL at --at, restart at once, keep streaming
  input-disconnect  the trace event stream is cut at --at and reconnects after --outage seconds
"""

import argparse
import json
import os
import signal
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "../../../.."))
sys.path.insert(0, os.path.join(HERE, "../keysink"))
import harness as h  # noqa: E402

RUN = "/tmp/faults/cl-mimicry"
CORPUS_DIR = "/tmp/bench/cl-mimicry"
SINK = "127.0.0.1:19297"
SINK_CONTROL = "127.0.0.1:19298"
INPUT = "127.0.0.1:19296"
METRICS = "127.0.0.1:19295"


def config():
    src = open(os.path.join(REPO, "rust/bench/scenarios/cl-mimicry/config.yaml")).read()
    src = src.replace("127.0.0.1:19195", METRICS).replace("http://127.0.0.1:19197/", f"http://{SINK}/")
    src = src.replace("127.0.0.1:19196", INPUT).replace("/tmp/bench/cl-mimicry/committees.json",
                                                        f"{CORPUS_DIR}/committees.json")
    src = src.replace('logging: "info"', 'logging: "info"\nntpServer: "127.0.0.1:1"')
    path = os.path.join(RUN, "config.yaml")
    with open(path, "w") as f:
        f.write(src)
    return path


class Replay:
    def __init__(self, rate, secs, tag):
        self.proc = h.Proc([f"{h.BIN}/hermes-corpus", "replay", "-addr", INPUT, "-in", f"{CORPUS_DIR}/corpus.ndjson",
                            "-loop", "-retime", "-conns", "2", "-rate", str(rate), "-duration", f"{secs}s"],
                           os.path.join(RUN, f"replay-{tag}.log"))

    def finish(self, timeout):
        self.proc.wait(timeout)
        return self.result()

    def cut(self):
        self.proc.signal(signal.SIGKILL)
        self.proc.wait(5)
        self.proc.log.close()

    def result(self):
        for line in reversed(open(self.proc.log_path).read().splitlines()):
            if line.startswith("{"):
                return json.loads(line)
        return {"sent": None}


def counts(samples):
    return {
        "produced": h.metric_sum(samples, "xatu_cl_mimicry_decorated_event_total"),
        "dropped_metric": h.metric_sum(samples, "xatu_processor_items_dropped_total", "output_http"),
        "failed_metric": h.metric_sum(samples, "xatu_processor_items_failed_total", "output_http"),
        "exported_metric": h.metric_sum(samples, "xatu_processor_items_exported_total", "output_http"),
    }


def start(binary, cfg, tag):
    return h.Proc([binary, "cl-mimicry", "--config", cfg], os.path.join(RUN, f"clm-{tag}.log"))


def ready():
    return bool(h.metrics(f"http://{METRICS}/metrics"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("binary")
    ap.add_argument("scenario")
    ap.add_argument("--rate", type=float, default=20000)
    ap.add_argument("--secs", type=float, default=30)
    ap.add_argument("--at", type=float, default=10)
    ap.add_argument("--outage", type=float, default=15)
    ap.add_argument("--delay", default="1s")
    ap.add_argument("--grace", type=float, default=30)
    ap.add_argument("--tag", default="")
    ap.add_argument("--variant", default="", help="suffix for the scenario name in the result")
    a = ap.parse_args()

    os.makedirs(RUN, exist_ok=True)
    h.build(REPO, "./rust/bench/faults/keysink", f"{h.BIN}/keysink")
    for pkg, out in (("./rust/bench/mocks/hermes-corpus", "hermes-corpus"),
                     ("./rust/bench/mocks/cl-mimicry-go", "cl-mimicry-go")):
        if not os.path.exists(f"{h.BIN}/{out}"):
            h.build(REPO, pkg, f"{h.BIN}/{out}")
    if not os.path.exists(f"{CORPUS_DIR}/corpus.ndjson"):
        os.makedirs(CORPUS_DIR, exist_ok=True)
        h.Proc([f"{h.BIN}/hermes-corpus", "gen", "-mode", "production", "-slots", "8", "-out",
                f"{CORPUS_DIR}/corpus.ndjson", "-committees", f"{CORPUS_DIR}/committees.json"],
               os.path.join(RUN, "gen.log")).wait(600)

    cfg = config()
    sink = h.KeySink(RUN, SINK, SINK_CONTROL, "")
    procs, replays = [], []
    result = {"component": "cl-mimicry", "scenario": a.scenario + (f"-{a.variant}" if a.variant else ""), "impl": os.path.basename(a.binary), "tag": a.tag,
              "rate": a.rate, "secs": a.secs}
    s = a.scenario
    sampler = h.Sampler(f"http://{METRICS}/metrics")
    try:
        comp = start(a.binary, cfg, "0")
        procs.append(comp)
        if not h.wait_for(ready, 60):
            raise RuntimeError("cl-mimicry did not start")
        time.sleep(1)
        sampler.start()
        if s in ("sink-slow", "sigterm"):
            sink.mode("delay", delay=a.delay)
        t0 = time.time()
        replays.append(Replay(a.rate, a.secs, "0"))
        time.sleep(a.at)
        totals = []
        shutdown = {}
        if s in ("sink-refuse", "sink-fail", "sink-hang"):
            sink.mode(s.split("-")[1])
            time.sleep(a.outage)
            sink.mode("ok")
        elif s == "sigterm":
            result["pre"] = counts(sampler.last)
            code, took = h.terminate(comp, a.grace)
            shutdown = {"exit_code": code, "shutdown_s": took, "sigkilled": code is None}
            sampler.running = False
            totals.append(counts(sampler.last))
        elif s == "sigkill":
            totals.append(counts(sampler.last))
            comp.kill()
            comp = start(a.binary, cfg, "1")
            procs.append(comp)
            restarted = time.time()
            h.wait_for(ready, 60, 0.05)
            result["restart_s"] = round(time.time() - restarted, 2)
            replays[-1].cut()
            replays.append(Replay(a.rate, max(1, a.secs - (time.time() - t0)), "1"))
        elif s == "input-disconnect":
            replays[-1].cut()
            time.sleep(a.outage)
            replays.append(Replay(a.rate, max(1, a.secs - (time.time() - t0)), "1"))
        elif s not in ("baseline", "sink-slow"):
            raise SystemExit(f"unknown scenario {s}")

        sent = 0
        for r in replays:
            r.proc.wait(a.secs + 120)
            got = r.result().get("sent")
            sent += got or 0
        if s != "sigterm":
            if s == "sink-slow":
                sink.settle(quiet=8, timeout=600)
            else:
                sink.settle(quiet=5, timeout=300)
            time.sleep(1)
            totals.append(counts(sampler.last))
            code, took = h.terminate(comp, a.grace)
            shutdown = {"exit_code": code, "shutdown_s": took, "sigkilled": code is None}
            sampler.running = False
        sink.mode("ok")
        sink.settle(quiet=2, timeout=30)
        st = sink.stats()
        total = {k: sum(t[k] for t in totals) for k in totals[0]}
        result.update(shutdown)
        result.update(total)
        result.update({
            "trace_events_sent": sent,
            "delivered": st["unique_ids"],
            "duplicated": st["duplicate_ids"],
            "lost": total["produced"] - st["unique_ids"],
            "sink_requests": st["requests"],
            "sink_rejected": st["rejected"],
            "sink_aborted": st["aborted"],
        })
    finally:
        sampler.running = False
        for r in replays:
            if r.proc.alive():
                r.cut()
        for p in procs:
            if p.alive():
                p.kill()
        sink.stop()
    print(json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
