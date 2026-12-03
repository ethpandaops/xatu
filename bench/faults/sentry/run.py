#!/usr/bin/env python3
import argparse
import json
import os
import signal
import subprocess
import sys
import time
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "../../.."))
WORK = "/tmp/bench/faults/sentry"
MOCK_ADDR = "127.0.0.1:25152"
SINK_ADDR = "127.0.0.1:25181"
SINK_CONTROL = "127.0.0.1:25182"
METRICS_ADDR = "127.0.0.1:29195"
EL_ADDR = "127.0.0.1:25160"
BINS = {"go": "/tmp/bin/xatu-go", "rust": "/tmp/bin/xatu-rust"}
TOPICS = [
    "attestation",
    "single_attestation",
    "block",
    "block_gossip",
    "head",
    "blob_sidecar",
    "chain_reorg",
    "finalized_checkpoint",
    "voluntary_exit",
    "contribution_and_proof",
]
CANARY = {"voluntary_exit": 5}


def call(url, body=None, timeout=5):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, method="POST" if body is not None else "GET")
    with urllib.request.urlopen(req, timeout=timeout) as r:
        raw = r.read()
    return json.loads(raw) if raw.strip() else {}


def wait_for(fn, timeout, interval=0.1):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            if fn():
                return True
        except (urllib.error.URLError, OSError, ValueError, KeyError):
            pass
        time.sleep(interval)
    return False


def mock(body=None):
    return call(f"http://{MOCK_ADDR}/control", body)


def sink(path, body=None):
    return call(f"http://{SINK_CONTROL}{path}", body)


def metrics():
    with urllib.request.urlopen(f"http://{METRICS_ADDR}/metrics", timeout=2) as r:
        text = r.read().decode()
    out = {}
    for line in text.splitlines():
        if line.startswith("#") or not line.strip():
            continue
        name = line.split("{", 1)[0].split(" ", 1)[0]
        for wanted in (
            "xatu_processor_items_dropped_total",
            "xatu_processor_items_failed_total",
            "xatu_processor_items_exported_total",
            "xatu_sentry_decorated_event_total",
        ):
            if name == wanted:
                out[wanted] = out.get(wanted, 0) + float(line.rsplit(" ", 1)[1])
    return out


class Run:
    def __init__(self, args):
        self.args = args
        self.impl = args.impl
        self.bin = args.bin or BINS[args.impl]
        self.procs = {}
        self.logs = {}
        self.seq_base = int(time.time() * 1000) * 1000
        self.mock_totals = {}
        self.result = {"scenario": args.scenario, "impl": args.impl, "rate_eps": args.rate}
        self.last_metrics = {}
        self.tag = f"{time.strftime('%H%M%S')}-{args.scenario}-{args.impl}"
        self.result["logs"] = os.path.join(WORK, self.tag + "-*.log")
        os.makedirs(WORK, exist_ok=True)

    def spawn(self, name, cmd):
        log = open(os.path.join(WORK, f"{self.tag}-{name}.log"), "ab")
        self.procs[name] = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)

    def start_mock(self, wait=True):
        self.seq_base += 10_000_000_000
        self.spawn("mock", ["/tmp/bin/beacon-sse-mock", "-addr", MOCK_ADDR, "-slot-seconds", str(self.args.slot_seconds), "-seq-base", str(self.seq_base), "-unique-attestations", "-max-pending-events", str(self.args.max_pending)])
        if wait and not wait_for(lambda: mock() is not None, 20):
            raise SystemExit("mock did not start")

    def kill_mock(self, sig=signal.SIGKILL, accumulate=True):
        if accumulate:
            self.idle()
            time.sleep(0.5)
            self.accumulate_mock()
        p = self.procs.pop("mock")
        p.send_signal(sig)
        p.wait()

    def accumulate_mock(self):
        state = mock()
        keys = ("written", "missed", "discarded", "replayed", "subscribes", "slow_closes")
        self.result.setdefault("mock_snapshots", []).append({k: sum(state.get(k, {}).values()) for k in keys})
        for k in keys:
            for t, v in state.get(k, {}).items():
                self.mock_totals.setdefault(k, {})
                self.mock_totals[k][t] = self.mock_totals[k].get(t, 0) + v
        return state

    def start_sink(self):
        self.spawn("sink", ["/tmp/bin/idsink", "-addr", SINK_ADDR, "-control", SINK_CONTROL, "-identity", "scrubbed"])
        if not wait_for(lambda: sink("/stats") is not None, 20):
            raise SystemExit("sink did not start")

    def config(self):
        path = os.path.join(WORK, "config.yaml")
        topics = "\n".join(f"    - {t}" for t in TOPICS)
        execution = ""
        if self.args.execution:
            execution = f"""
execution:
  enabled: true
  rpcAddress: http://{EL_ADDR}
  fetchInterval: 2
  processingInterval: 500
  stateSize:
    enabled: true
    triggerMode: interval
    intervalSeconds: 2
"""
        with open(path, "w") as f:
            f.write(f"""logging: info
metricsAddr: "{METRICS_ADDR}"
name: fault-sentry
labels:
  bench: faults
ntpServer: 127.0.0.1
ethereum:
  beaconNodeAddress: http://{MOCK_ADDR}
  beaconSubscriptions:
{topics}
beaconCommittees:
  enabled: {str(self.args.committees).lower()}
proposerDuty:
  enabled: true
{execution}
outputs:
  - name: faults
    type: http
    config:
      address: http://{SINK_ADDR}/
      maxQueueSize: {self.args.queue}
      batchTimeout: 100ms
      exportTimeout: {self.args.export_timeout}
      maxExportBatchSize: 512
      workers: 4
""")
        return path

    def start_el(self):
        self.spawn("el", ["/tmp/bin/el-rpc-mock", "-addr", EL_ADDR, "-step", "1s"])
        if not wait_for(lambda: call(f"http://{EL_ADDR}/control") is not None, 20):
            raise SystemExit("el mock did not start")

    def start_sentry(self):
        self.sentry_started = time.monotonic()
        self.spawn("sentry", [self.bin, "sentry", "--config", self.config()])

    def wait_ready(self, timeout=120):
        start = time.monotonic()
        mock({"rates": CANARY})
        before = sink("/stats")["by_name"].get("BEACON_API_ETH_V1_EVENTS_VOLUNTARY_EXIT_V2", {}).get("events", 0)
        ok = wait_for(
            lambda: sink("/stats")["by_name"].get("BEACON_API_ETH_V1_EVENTS_VOLUNTARY_EXIT_V2", {}).get("events", 0) > before
            and all(mock()["subscribers"].get(t, 0) >= 1 for t in TOPICS),
            timeout,
            0.2,
        )
        mock({"rates": {k: 0 for k in CANARY}})
        if not ok:
            raise SystemExit(f"{self.impl} sentry never became ready")
        return time.monotonic() - start

    def rates(self, total):
        single = int(total * 0.7)
        return {
            "single_attestation": single,
            "attestation": total - single - 30,
            "contribution_and_proof": 20,
            "voluntary_exit": 5,
            "head": 2,
            "block_gossip": 1,
            "block": 1,
            "blob_sidecar": 1,
            "chain_reorg": 0,
            "finalized_checkpoint": 0,
        }

    def begin_load(self):
        time.sleep(2)
        mock({"reset": True})
        sink("/reset", {})
        self.mock_totals = {}
        self.base_metrics = self.scrape()
        mock({"rates": self.rates(self.args.rate)})
        self.load_started = time.monotonic()

    def idle(self):
        mock({"rates": {t: 0 for t in TOPICS}})

    def scrape(self):
        try:
            self.last_metrics = metrics()
        except (urllib.error.URLError, OSError):
            pass
        p = self.procs.get("sentry")
        if p is not None:
            try:
                with open(f"/proc/{p.pid}/status") as f:
                    for line in f:
                        if line.startswith("VmRSS:"):
                            rss = int(line.split()[1]) // 1024
                            self.result["rss_max_mb"] = max(self.result.get("rss_max_mb", 0), rss)
            except OSError:
                pass
        return dict(self.last_metrics)

    def stop_sentry(self, sig=signal.SIGTERM, timeout=300):
        p = self.procs.pop("sentry")
        self.scrape()
        sent = time.monotonic()
        p.send_signal(sig)
        while p.poll() is None and time.monotonic() - sent < timeout:
            self.scrape()
            time.sleep(0.1)
        if p.poll() is None:
            p.kill()
            p.wait()
            return {"exit_code": None, "shutdown_s": None, "timed_out": True}
        return {"exit_code": p.returncode, "shutdown_s": round(time.monotonic() - sent, 2)}

    def sleep_load(self, seconds):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            self.scrape()
            time.sleep(min(0.5, max(0, end - time.monotonic())))

    def finish(self, shutdown):
        self.idle()
        time.sleep(0.5)
        self.accumulate_mock()
        stats = sink("/stats")
        m = self.mock_totals
        written = sum(m.get("written", {}).values())
        replayed = sum(m.get("replayed", {}).values())
        sse = {n: c for n, c in stats["by_name"].items() if n.startswith("BEACON_API_ETH_V1_EVENTS_")}
        delivered = sum(c["events"] for c in sse.values())
        unique = sum(c["unique"] for c in sse.values())
        produced = written - replayed
        delta = {k: round(self.last_metrics.get(k, 0) - self.base_metrics.get(k, 0)) for k in self.last_metrics}
        lost = produced - unique
        counted = delta.get("xatu_processor_items_dropped_total", 0) + delta.get("xatu_processor_items_failed_total", 0)
        self.result.update(
            {
                "produced": produced,
                "written": written,
                "replayed": replayed,
                "delivered": delivered,
                "unique": unique,
                "lost": lost,
                "duplicated": delivered - unique,
                "gap_missed": sum(m.get("missed", {}).values()) + sum(m.get("discarded", {}).values()),
                "subscribes": m.get("subscribes", {}),
                "slow_closes": m.get("slow_closes", {}),
                "subscribers_at_end": {t: v for t, v in self.final_subscribers.items() if t in TOPICS},
                "metrics_delta": delta,
                "loss_counted": lost <= 0 or counted >= lost,
                "other_events": {n: c["events"] for n, c in stats["by_name"].items() if n not in sse},
                "sse_by_name": {n.removeprefix("BEACON_API_ETH_V1_EVENTS_"): [c["events"], c["unique"]] for n, c in sse.items()},
                "written_by_topic": m.get("written", {}),
                "sink_rejected": stats["rejected"],
                "sink_aborted": stats["aborted"],
                **shutdown,
            }
        )

    def cleanup(self):
        for p in self.procs.values():
            if p.poll() is None:
                p.kill()
                p.wait()


def scenario_sigterm(r):
    r.sleep_load(r.args.duration)
    r.final_subscribers = mock()["subscribers"]
    return r.stop_sentry()


def scenario_sigkill(r):
    r.sleep_load(r.args.duration / 2)
    p = r.procs.pop("sentry")
    p.kill()
    p.wait()
    killed = time.monotonic()
    time.sleep(r.args.restart_delay)
    r.start_sentry()
    ready = wait_for(lambda: all(mock()["subscribers"].get(t, 0) >= 1 for t in TOPICS), 120, 0.2)
    r.result["restart_to_subscribed_s"] = round(time.monotonic() - killed, 2) if ready else None
    r.sleep_load(r.args.duration / 2)
    r.final_subscribers = mock()["subscribers"]
    return r.stop_sentry()


def scenario_sink_outage(r):
    r.sleep_load(5)
    sink("/mode", {"mode": r.args.sink_mode, "status": 503})
    r.sleep_load(r.args.outage)
    sink("/mode", {"mode": "ok"})
    r.sleep_load(r.args.duration)
    r.final_subscribers = mock()["subscribers"]
    return r.stop_sentry()


def scenario_sink_slow(r):
    sink("/mode", {"mode": "ok", "delay_ms": r.args.delay_ms})
    r.sleep_load(r.args.duration)
    r.final_subscribers = mock()["subscribers"]
    if not r.args.slow_shutdown:
        sink("/mode", {"mode": "ok"})
    return r.stop_sentry()


def scenario_sse_kick(r):
    r.sleep_load(5)
    if r.args.replay:
        mock({"replay": r.args.replay})
    gaps = []
    for _ in range(r.args.kicks):
        before = sum(mock()["subscribes"].values())
        mock({"kick": True})
        kicked = time.monotonic()
        back = wait_for(lambda: sum(mock()["subscribes"].values()) >= before + len(TOPICS), 60, 0.05)
        gaps.append(round(time.monotonic() - kicked, 2) if back else None)
        r.sleep_load(r.args.duration / r.args.kicks)
    mock({"replay": 0})
    r.result["resubscribe_s"] = gaps
    r.final_subscribers = mock()["subscribers"]
    return r.stop_sentry()


def scenario_beacon_restart(r):
    r.sleep_load(5)
    r.kill_mock()
    killed = time.monotonic()
    time.sleep(r.args.outage)
    r.start_mock()
    mock({"rates": r.rates(r.args.rate)})
    back = wait_for(lambda: all(mock()["subscribers"].get(t, 0) >= 1 for t in TOPICS), 120, 0.1)
    r.result["resubscribed_after_restart_s"] = round(time.monotonic() - killed - r.args.outage, 2) if back else None
    r.sleep_load(r.args.duration)
    r.final_subscribers = mock()["subscribers"]
    return r.stop_sentry()


def scenario_beacon_503(r):
    r.sleep_load(5)
    mock({"fail": {"/eth/v1/events": 503}, "kick": True})
    r.sleep_load(r.args.outage)
    mock({"fail": {"/eth/v1/events": 0}})
    restored = time.monotonic()
    back = wait_for(lambda: all(mock()["subscribers"].get(t, 0) >= 1 for t in TOPICS), 120, 0.1)
    r.result["resubscribed_after_503_s"] = round(time.monotonic() - restored, 2) if back else None
    r.sleep_load(r.args.duration)
    r.final_subscribers = mock()["subscribers"]
    return r.stop_sentry()


def scenario_vanish(r):
    r.sleep_load(5)
    port = MOCK_ADDR.rsplit(":", 1)[1]
    mock({"rates": {t: 0 for t in TOPICS}})
    time.sleep(0.5)
    r.accumulate_mock()
    rules = [
        ["OUTPUT", "-o", "lo", "-p", "tcp", "--sport", port, "-j", "DROP"],
        ["OUTPUT", "-o", "lo", "-p", "tcp", "--dport", port, "-j", "DROP"],
    ]
    for rule in rules:
        subprocess.run(["sudo", "iptables", "-I", *rule], check=True)
    try:
        r.kill_mock(accumulate=False)
        subprocess.run(["sudo", "ss", "-K", f"( sport = :{port} )"], check=True, stdout=subprocess.DEVNULL)
        r.sleep_load(r.args.outage)
        r.start_mock(wait=False)
    finally:
        for rule in rules:
            subprocess.run(["sudo", "iptables", "-D", *rule], check=True)
    healed = time.monotonic()
    wait_for(lambda: mock() is not None, 20)
    mock({"rates": r.rates(r.args.rate)})
    back = wait_for(lambda: all(mock()["subscribers"].get(t, 0) >= 1 for t in TOPICS), r.args.duration, 0.2)
    r.result["resubscribed_after_heal_s"] = round(time.monotonic() - healed, 2) if back else None
    r.sleep_load(max(0, r.args.duration - (time.monotonic() - healed)))
    r.final_subscribers = mock()["subscribers"]
    return r.stop_sentry()


def scenario_beacon_down_at_start(r):
    r.final_subscribers = {}
    return {}


def scenario_el_fail(r):
    def el(body=None):
        return call(f"http://{EL_ADDR}/control", body)

    r.sleep_load(10)
    before = el()["stats"]
    el({"failRpc": True})
    r.sleep_load(r.args.outage)
    el({"failRpc": False})
    r.sleep_load(r.args.duration)
    after = el()["stats"]
    r.result["el_stats"] = {k: after.get(k, 0) - before.get(k, 0) for k in after}
    r.final_subscribers = mock()["subscribers"]
    return r.stop_sentry()


def scenario_fetch_fail(r):
    prefixes = {p: r.args.fail_status for p in r.args.fail_paths.split(",")}
    r.sleep_load(5)
    mock({"fail": prefixes})
    r.sleep_load(r.args.outage)
    mock({"fail": {p: 0 for p in prefixes}})
    r.sleep_load(r.args.duration)
    r.final_subscribers = mock()["subscribers"]
    return r.stop_sentry()


SCENARIOS = {
    "sigterm": scenario_sigterm,
    "sigkill": scenario_sigkill,
    "sink-outage": scenario_sink_outage,
    "sink-slow": scenario_sink_slow,
    "sse-kick": scenario_sse_kick,
    "beacon-restart": scenario_beacon_restart,
    "beacon-503": scenario_beacon_503,
    "vanish": scenario_vanish,
    "fetch-fail": scenario_fetch_fail,
    "el-fail": scenario_el_fail,
}


def main():
    ap = argparse.ArgumentParser(description="Runs one sentry fault scenario against one binary and prints a JSON line.")
    ap.add_argument("scenario", choices=sorted([*SCENARIOS, "beacon-down-at-start"]))
    ap.add_argument("impl", choices=["go", "rust"])
    ap.add_argument("--bin")
    ap.add_argument("--rate", type=int, default=5000, help="SSE events per second offered while loaded")
    ap.add_argument("--duration", type=float, default=20)
    ap.add_argument("--outage", type=float, default=20)
    ap.add_argument("--restart-delay", type=float, default=3)
    ap.add_argument("--kicks", type=int, default=3)
    ap.add_argument("--replay", type=int, default=0)
    ap.add_argument("--delay-ms", type=int, default=1000)
    ap.add_argument("--slow-shutdown", action="store_true", help="keep the sink slow while the sentry shuts down")
    ap.add_argument("--sink-mode", default="down", choices=["down", "error", "hang"])
    ap.add_argument("--queue", type=int, default=51200)
    ap.add_argument("--export-timeout", default="30s")
    ap.add_argument("--slot-seconds", type=int, default=12)
    ap.add_argument("--committees", action="store_true")
    ap.add_argument("--execution", action="store_true")
    ap.add_argument("--fail-paths", default="/eth/v1/validator/duties/proposer,/eth/v2/beacon/blocks")
    ap.add_argument("--fail-status", type=int, default=500)
    ap.add_argument("--max-pending", type=int, default=0, help="the mock closes a stream whose unwritten events stay at this many for over a second, as Teku does (0: never)")
    ap.add_argument("--out")
    args = ap.parse_args()

    r = Run(args)
    try:
        r.start_sink()
        if args.execution or args.scenario == "el-fail":
            args.execution = True
            r.start_el()
        if args.scenario == "beacon-down-at-start":
            r.start_sentry()
            time.sleep(args.outage)
            r.start_mock()
            up = time.monotonic()
            r.result["ready_after_beacon_up_s"] = round(r.wait_ready() + 0, 2)
            r.result["ready_after_beacon_up_s"] = round(time.monotonic() - up, 2)
            r.result["sentry_alive_while_down"] = True
        else:
            r.start_mock()
            r.start_sentry()
            r.result["ready_s"] = round(r.wait_ready(), 2)
        r.begin_load()
        if args.scenario == "beacon-down-at-start":
            r.sleep_load(args.duration)
            r.final_subscribers = mock()["subscribers"]
            shutdown = r.stop_sentry()
        else:
            shutdown = SCENARIOS[args.scenario](r)
        r.finish(shutdown)
    finally:
        r.cleanup()
    line = json.dumps(r.result, sort_keys=True)
    print(line)
    if args.out:
        with open(args.out, "a") as f:
            f.write(line + "\n")


if __name__ == "__main__":
    sys.exit(main())
