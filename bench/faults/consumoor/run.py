#!/usr/bin/env python3
"""Runs one consumoor fault scenario against one binary and prints a JSON result line.

Usage: run.py <scenario> <binary> [--out DIR]

Every event carries a unique id (its slot, and its block root), so loss and duplication are exact:
ClickHouse writes go to faults.beacon_api_eth_v1_events_head, a plain MergeTree that neither
replicates nor deduplicates, and every row is counted by id.
"""

import argparse
import json
import os
import signal
import subprocess
import sys
import threading
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "../../../.."))
TOOL = os.environ.get("FAULTS_TOOL", "/tmp/bin/consumoor-faults")
CH_CONTAINER = "xatu-clickhouse-01"
KAFKA_CONTAINER = "xatu-kafka"
TABLE = "faults.beacon_api_eth_v1_events_head"
REJECTED_SLOT_BASE = 4_000_000_000
PARTITIONS = 4
GRACE_SECONDS = 30
HARD_STOP_SECONDS = 120

SCENARIOS = {
    "sigterm": {"rate": 4000, "seconds": 30, "dlq": True},
    "sigkill": {"rate": 4000, "seconds": 30, "dlq": True},
    "rebalance-term": {"rate": 4000, "seconds": 40, "dlq": True},
    "rebalance-kill": {"rate": 4000, "seconds": 40, "dlq": True},
    "rebalance-slow": {"rate": 4000, "seconds": 40, "dlq": True, "slow": 0.0005},
    "rollout": {"rate": 4000, "seconds": 40, "dlq": True},
    "ch-down": {"rate": 4000, "seconds": 45, "dlq": True},
    "ch-hang": {"rate": 4000, "seconds": 45, "dlq": True},
    "ch-slow": {"rate": 4000, "seconds": 45, "dlq": True},
    "ch-schema": {"rate": 4000, "seconds": 40, "dlq": True},
    "ch-reject": {"rate": 4000, "seconds": 30, "dlq": True, "poison": "rejected", "every": 997},
    "ch-reject-nodlq": {"rate": 4000, "seconds": 30, "dlq": False, "poison": "rejected", "every": 997},
    "sigterm-ch-down": {"rate": 4000, "seconds": 30, "dlq": True},
    "sigterm-ch-hang": {"rate": 4000, "seconds": 30, "dlq": True, "query_timeout": "30s"},
    "kafka-restart": {"rate": 4000, "seconds": 45, "dlq": True},
    "poison-garbage": {"rate": 4000, "seconds": 30, "dlq": True, "poison": "garbage", "every": 499},
    "poison-garbage-nodlq": {"rate": 4000, "seconds": 30, "dlq": False, "poison": "garbage", "every": 4999},
    "poison-invalid": {"rate": 4000, "seconds": 30, "dlq": True, "poison": "invalid", "every": 499},
    "poison-invalid-nodlq": {"rate": 4000, "seconds": 30, "dlq": False, "poison": "invalid", "every": 499},
    "poison-unrouted": {"rate": 4000, "seconds": 30, "dlq": True, "poison": "unrouted", "every": 4999},
}

COUNTERS = [
    "xatu_consumoor_messages_consumed_total",
    "xatu_consumoor_rows_written_total",
    "xatu_consumoor_messages_rejected_total",
    "xatu_consumoor_decode_errors_total",
    "xatu_consumoor_dlq_writes_total",
    "xatu_consumoor_dlq_errors_total",
    "xatu_consumoor_write_errors_total",
    "xatu_consumoor_write_retries_total",
    "xatu_consumoor_group_retries_total",
]


def sh(cmd, check=True, timeout=120):
    r = subprocess.run(cmd, shell=True, capture_output=True, text=True, timeout=timeout)
    if check and r.returncode != 0:
        raise RuntimeError(f"{cmd}: {r.stderr.strip()}")
    return r.stdout


def ch(query, check=True):
    return sh(f"docker exec -i {CH_CONTAINER} clickhouse client -q {json.dumps(query)}", check=check)


def ch_ready(timeout=120):
    end = time.time() + timeout
    while time.time() < end:
        try:
            if ch("SELECT 1", check=True).strip() == "1":
                return True
        except Exception:
            pass
        time.sleep(1)
    return False


def tool(*args):
    return json.loads(sh(" ".join([TOOL, *args])).strip().splitlines()[-1])


def scrape(port):
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/metrics", timeout=2) as r:
            text = r.read().decode()
    except Exception:
        return None
    out = {}
    for line in text.splitlines():
        if line.startswith("#"):
            continue
        name, _, rest = line.partition(" ")
        base = name.split("{", 1)[0]
        if base not in COUNTERS:
            continue
        key = base
        if "reason=" in name:
            key = base + ":" + name.split('reason="', 1)[1].split('"', 1)[0]
        try:
            out[key] = out.get(key, 0) + float(rest.split()[0])
        except (ValueError, IndexError):
            pass
    return out


def rss_kb(pid):
    try:
        with open(f"/proc/{pid}/status") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    return int(line.split()[1])
    except OSError:
        pass
    return 0


class Instance:
    def __init__(self, binary, cfg_path, port, log_path):
        self.port = port
        self.log = open(log_path, "ab")
        self.proc = subprocess.Popen(
            [binary, "consumoor", "--config", cfg_path], stdout=self.log, stderr=subprocess.STDOUT, start_new_session=True
        )
        self.metrics = {}
        self.max_rss_kb = 0
        self.started = time.time()
        self.exit_code = None
        self.shutdown_s = None
        self._stop = False
        self._thread = threading.Thread(target=self._watch, daemon=True)
        self._thread.start()

    def _watch(self):
        while not self._stop and self.proc.poll() is None:
            m = scrape(self.port)
            if m is not None:
                self.metrics = m
            self.max_rss_kb = max(self.max_rss_kb, rss_kb(self.proc.pid))
            time.sleep(0.5)

    def wait_ready(self, timeout=60):
        end = time.time() + timeout
        while time.time() < end:
            if self.proc.poll() is not None:
                return False
            if scrape(self.port) is not None:
                return True
            time.sleep(0.2)
        return False

    def stop(self, sig=signal.SIGTERM):
        start = time.time()
        if self.proc.poll() is None:
            self.proc.send_signal(sig)
        try:
            self.proc.wait(timeout=HARD_STOP_SECONDS)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
        self.shutdown_s = round(time.time() - start, 2)
        self.exit_code = self.proc.returncode
        self._stop = True
        self._thread.join(timeout=5)
        self.log.close()
        return self


class Run:
    def __init__(self, scenario, binary, out):
        self.scenario = scenario
        self.binary = binary
        self.params = SCENARIOS[scenario]
        stamp = f"{int(time.time())}-{os.getpid()}"
        self.topic = f"faults-consumoor-{scenario}-{stamp}"
        self.group_prefix = f"faults-{stamp}"
        self.group = f"{self.group_prefix}-{self.topic}"
        self.dlq = f"{self.topic}-dlq" if self.params["dlq"] else ""
        self.out = os.path.join(out, f"{scenario}-{os.path.basename(binary)}-{stamp}")
        os.makedirs(self.out, exist_ok=True)
        self.map_path = os.path.join(self.out, "produced.tsv")
        self.instances = []
        self.events = []
        self.snapshots = []
        self.t0 = time.time()
        tool("-mode", "produce", "-topic", self.topic, "-partitions", str(PARTITIONS), "-count", "0", "-map", self.map_path)
        if self.dlq:
            tool("-mode", "produce", "-topic", self.dlq, "-partitions", "1", "-count", "0", "-map", os.devnull)

    def note(self, what):
        self.events.append({"t": round(time.time() - self.t0, 2), "event": what})

    def config(self, port):
        with open(os.path.join(HERE, "config.yaml")) as f:
            text = f.read()
        text = (
            text.replace("__PORT__", str(port))
            .replace("__TOPIC__", self.topic)
            .replace("__GROUP__", self.group_prefix)
            .replace("__DLQ__", self.dlq)
            .replace('logging: "info"', f'logging: "{os.environ.get("FAULTS_LOGGING", "info")}"')
            .replace("queryTimeout: 10s", f"queryTimeout: {self.params.get('query_timeout', '10s')}")
        )
        path = os.path.join(self.out, f"config-{port}.yaml")
        with open(path, "w") as f:
            f.write(text)
        return path

    def start(self, port=19300, binary=None):
        inst = Instance(binary or self.binary, self.config(port), port, os.path.join(self.out, f"consumoor-{port}.log"))
        self.instances.append(inst)
        if not inst.wait_ready():
            self.note(f"instance on {port} not ready")
        else:
            self.note(f"instance on {port} ready")
        return inst

    def stop(self, inst, sig=signal.SIGTERM):
        self.note(f"{signal.Signals(sig).name} instance on {inst.port}")
        inst.stop(sig)
        self.note(f"instance on {inst.port} exited code={inst.exit_code} after {inst.shutdown_s}s")
        return inst

    def produce(self, seconds=None, start=0):
        rate = self.params["rate"]
        count = int(rate * (seconds or self.params["seconds"]))
        args = [
            TOOL, "-mode", "produce", "-topic", self.topic, "-partitions", str(PARTITIONS),
            "-start", str(start), "-count", str(count), "-rate", str(rate), "-map", self.map_path,
        ]
        if self.params.get("poison"):
            args += ["-poison", self.params["poison"], "-poison-every", str(self.params["every"])]
        log = open(os.path.join(self.out, "producer.log"), "ab")
        return subprocess.Popen(args, stdout=subprocess.PIPE, stderr=log, text=True)

    def offsets(self):
        return tool("-mode", "offsets", "-topic", self.topic, "-group", self.group)

    def produced(self):
        rows = {}
        with open(self.map_path) as f:
            for line in f:
                fields = line.rstrip("\n").split("\t")
                if len(fields) == 4:
                    rows[int(fields[0])] = (int(fields[1]), int(fields[2]), fields[3])
        return rows

    def present(self):
        counts = {}
        for line in ch(f"SELECT slot, count() FROM {TABLE} GROUP BY slot FORMAT TSV").splitlines():
            slot, n = line.split("\t")
            slot = int(slot)
            ident = slot - REJECTED_SLOT_BASE if slot >= REJECTED_SLOT_BASE else slot
            counts[ident] = counts.get(ident, 0) + int(n)
        return counts

    def dlq_records(self):
        if not self.dlq:
            return {}, {"total": 0, "by_reason": {}}
        path = os.path.join(self.out, "dlq.tsv")
        summary = tool("-mode", "dlq", "-topic", self.dlq, "-map", path)
        recs = {}
        if not os.path.exists(path):
            return recs, summary
        with open(path) as f:
            for line in f:
                reason, _topic, p, o, _size = line.rstrip("\n").split("\t")
                recs.setdefault((int(p), int(o)), []).append(reason)
        return recs, summary

    def snapshot(self, label):
        offs = self.offsets()
        self.snapshots.append((label, {int(p): o for p, o in offs["committed"].items()}, set(self.present())))
        self.note(f"{label}: committed {offs['committed']}")

    def check_snapshots(self, produced, dlq):
        out = {}
        for label, committed, present in self.snapshots:
            missing = 0
            committed_valid = 0
            for ident, (p, o, kind) in produced.items():
                if kind != "valid" or p < 0 or o >= committed.get(p, 0):
                    continue
                committed_valid += 1
                if ident not in present and (p, o) not in dlq:
                    missing += 1
            out[label] = {"committed_valid": committed_valid, "committed_not_durable": missing, "rows_in_ch": len(present)}
        return out

    def wait_drained(self, timeout=120, stable_for=4):
        end = time.time() + timeout
        last, stable = None, 0
        while time.time() < end:
            offs = self.offsets()
            ends = offs["end"]
            committed = offs["committed"]
            caught_up = all(committed.get(p, -1) >= e for p, e in ends.items() if e > 0)
            rows = ch(f"SELECT count() FROM {TABLE}").strip()
            if caught_up and rows == last:
                stable += 1
                if stable >= stable_for:
                    return True
            else:
                stable = 0
            last = rows
            time.sleep(1)
        return False

    def finish(self, producer, drained=None):
        prod_out, _ = producer.communicate(timeout=600)
        prod = json.loads(prod_out.strip().splitlines()[-1])
        if drained is None:
            drained = self.wait_drained()
        self.note(f"drained={drained}")
        for inst in self.instances:
            if inst.exit_code is None:
                self.stop(inst)
        produced = self.produced()
        present = self.present()
        dlq, dlq_summary = self.dlq_records()
        valid = {i for i, (p, o, k) in produced.items() if k == "valid" and p >= 0}
        poison = {i for i, (p, o, k) in produced.items() if k != "valid" and p >= 0}
        delivered = valid & present.keys()
        dlq_valid = {i for i in valid - delivered if (produced[i][0], produced[i][1]) in dlq}
        final_committed = {int(k): v for k, v in self.offsets()["committed"].items()}
        undelivered = valid - delivered - dlq_valid
        pending = {i for i in undelivered if produced[i][1] >= final_committed.get(produced[i][0], 0)}
        lost = undelivered - pending
        poison_dropped = {
            i for i in poison if (produced[i][0], produced[i][1]) not in dlq and i not in present and produced[i][1] < final_committed.get(produced[i][0], 0)
        }
        poison_unaccounted = {
            i for i in poison if (produced[i][0], produced[i][1]) not in dlq and i not in present
        }
        dup_rows = sum(n - 1 for i, n in present.items() if i in valid and n > 1)
        dup_events = sum(1 for i, n in present.items() if i in valid and n > 1)
        dlq_dups = sum(len(v) - 1 for v in dlq.values() if len(v) > 1)
        with open(os.path.join(self.out, "duplicates.tsv"), "w") as f:
            for i in sorted(i for i, n in present.items() if n > 1):
                p, o, _ = produced.get(i, (-1, -1, ""))
                f.write(f"{i}\t{p}\t{o}\t{present[i]}\n")
        with open(os.path.join(self.out, "lost.tsv"), "w") as f:
            for i in sorted(lost):
                f.write(f"{i}\t{produced[i][0]}\t{produced[i][1]}\n")
        totals = {}
        for inst in self.instances:
            for k, v in inst.metrics.items():
                totals[k] = totals.get(k, 0) + v
        result = {
            "scenario": self.scenario,
            "binary": self.binary,
            "produced": prod["produced"],
            "produce_failed": prod["failed"],
            "valid": len(valid),
            "poison": len(poison),
            "delivered": len(delivered),
            "lost": len(lost),
            "lost_sample": sorted(lost)[:10],
            "pending_uncommitted": len(pending),
            "dlq_valid": len(dlq_valid),
            "dlq_total": dlq_summary["total"],
            "dlq_by_reason": dlq_summary["by_reason"],
            "poison_not_in_dlq": len(poison_unaccounted),
            "poison_dropped": len(poison_dropped),
            "dup_events": dup_events,
            "dup_rows": dup_rows,
            "dlq_dup_records": dlq_dups,
            "rows_in_ch": sum(present.values()),
            "drained": drained,
            "metrics": {k: int(v) for k, v in sorted(totals.items())},
            "instances": [
                {
                    "port": i.port,
                    "exit_code": i.exit_code,
                    "shutdown_s": i.shutdown_s,
                    "max_rss_mb": round(i.max_rss_kb / 1024, 1),
                    "uptime_s": round(time.time() - i.started, 1),
                }
                for i in self.instances
            ],
            "committed_snapshots": self.check_snapshots(produced, dlq),
            "timeline": self.events,
            "out": self.out,
        }
        return result


def reset_table():
    ch(f"TRUNCATE TABLE {TABLE}")
    cols = ch(
        "SELECT name FROM system.columns WHERE database = 'faults' AND table = 'beacon_api_eth_v1_events_head' "
        "AND name IN ('slow', 'reject', 'epoch_gone') FORMAT TSV"
    ).split()
    for c in cols:
        if c == "epoch_gone":
            ch(f"ALTER TABLE {TABLE} RENAME COLUMN epoch_gone TO epoch")
        else:
            ch(f"ALTER TABLE {TABLE} DROP COLUMN {c}")


def set_slow(per_row):
    ch(f"ALTER TABLE {TABLE} ADD COLUMN IF NOT EXISTS slow UInt8 MATERIALIZED sleepEachRow({per_row})")


def clear_slow():
    ch(f"ALTER TABLE {TABLE} DROP COLUMN IF EXISTS slow")


def kafka_ready(timeout=120):
    end = time.time() + timeout
    while time.time() < end:
        r = subprocess.run(f"{TOOL} -mode offsets -topic __consumer_offsets -group x", shell=True, capture_output=True, timeout=30)
        if r.returncode == 0:
            return True
        time.sleep(1)
    return False


def scenario_sigterm(r, sig=signal.SIGTERM):
    a = r.start()
    p = r.produce()
    time.sleep(12)
    r.stop(a, sig)
    r.snapshot("after_stop")
    time.sleep(2)
    r.start()
    return r.finish(p)


def scenario_sigkill(r):
    return scenario_sigterm(r, signal.SIGKILL)


def scenario_rebalance(r, second_sig):
    if r.params.get("slow"):
        set_slow(r.params["slow"])
    a = r.start(19300)
    p = r.produce()
    time.sleep(8)
    b = r.start(19301)
    time.sleep(12)
    r.stop(b, second_sig)
    r.snapshot("after_second_member_stop")
    time.sleep(10)
    if r.params.get("slow"):
        clear_slow()
        r.note("slow inserts cleared")
    res = r.finish(p)
    return res


def scenario_rollout(r, new_binary):
    old = r.start(19300)
    p = r.produce()
    time.sleep(8)
    new = r.start(19301, new_binary)
    time.sleep(12)
    new_consumed_while_old_alive = new.metrics.get("xatu_consumoor_messages_consumed_total", 0)
    r.stop(old)
    r.snapshot("after_old_pod_stop")
    stop = time.time()
    resumed_after = None
    base = new.metrics.get("xatu_consumoor_messages_consumed_total", 0)
    while time.time() - stop < 60:
        if new.metrics.get("xatu_consumoor_messages_consumed_total", 0) > base:
            resumed_after = round(time.time() - stop, 1)
            break
        time.sleep(0.2)
    res = r.finish(p)
    res.update(
        {
            "new_binary": new_binary,
            "new_pod_consumed_while_old_alive": int(new_consumed_while_old_alive),
            "new_pod_resumed_after_old_stop_s": resumed_after,
            "join_errors_in_new_pod_log": sum(
                1 for line in open(os.path.join(r.out, "consumoor-19301.log"), errors="replace") if "INCONSISTENT_GROUP_PROTOCOL" in line or "inconsistent group protocol" in line.lower()
            ),
        }
    )
    return res


def scenario_ch_outage(r, down, up, sigterm_while_down=False):
    a = r.start()
    p = r.produce()
    time.sleep(8)
    down()
    r.note("clickhouse down")
    if sigterm_while_down:
        time.sleep(10)
        r.stop(a)
        up()
        r.note("clickhouse up")
        r.snapshot("after_stop")
        r.start()
        return r.finish(p)
    rss_before = a.max_rss_kb
    consumed_before = a.metrics.get("xatu_consumoor_messages_consumed_total", 0)
    time.sleep(30)
    rss_during = a.max_rss_kb
    consumed_during = a.metrics.get("xatu_consumoor_messages_consumed_total", 0)
    up()
    r.note("clickhouse up")
    recovered_at = None
    base = int(ch(f"SELECT count() FROM {TABLE}").strip() or 0)
    t_up = time.time()
    while time.time() - t_up < 120:
        if int(ch(f"SELECT count() FROM {TABLE}").strip() or 0) > base:
            recovered_at = round(time.time() - t_up, 1)
            break
        time.sleep(0.5)
    res = r.finish(p)
    res.update(
        {
            "max_rss_mb_before_outage": round(rss_before / 1024, 1),
            "max_rss_mb_during_outage": round(rss_during / 1024, 1),
            "consumed_during_outage": int(consumed_during - consumed_before),
            "first_insert_after_recovery_s": recovered_at,
        }
    )
    return res


def ch_stop():
    sh(f"docker stop -t 5 {CH_CONTAINER}")


def ch_start():
    sh(f"docker start {CH_CONTAINER}")
    ch_ready()


def scenario_ch_slow(r):
    a = r.start()
    p = r.produce()
    time.sleep(8)
    set_slow(0.0015)
    r.note("slow inserts on")
    rss_before = a.max_rss_kb
    time.sleep(30)
    rss_during = a.max_rss_kb
    clear_slow()
    r.note("slow inserts off")
    res = r.finish(p)
    res.update({"max_rss_mb_before_slow": round(rss_before / 1024, 1), "max_rss_mb_during_slow": round(rss_during / 1024, 1)})
    return res


def scenario_ch_schema(r):
    r.start()
    p = r.produce()
    time.sleep(8)
    ch(f"ALTER TABLE {TABLE} RENAME COLUMN epoch TO epoch_gone")
    r.note("column epoch renamed away")
    time.sleep(20)
    ch(f"ALTER TABLE {TABLE} RENAME COLUMN epoch_gone TO epoch")
    r.note("column epoch restored")
    return r.finish(p)


def scenario_ch_reject(r):
    ch(f"ALTER TABLE {TABLE} ADD COLUMN reject UInt32 MATERIALIZED toUInt32(if(slot >= {REJECTED_SLOT_BASE}, 'x', '1'))")
    r.start()
    p = r.produce()
    if r.dlq:
        return r.finish(p)
    time.sleep(r.params["seconds"] + 10)
    stuck = r.offsets()
    r.note(f"blocked offsets: {stuck}")
    ch(f"ALTER TABLE {TABLE} DROP COLUMN reject")
    r.note("reject column dropped")
    res = r.finish(p)
    res["blocked_lag_before_fix"] = sum(e - stuck["committed"].get(k, 0) for k, e in stuck["end"].items())
    return res


def scenario_kafka_restart(r):
    r.start()
    p = r.produce()
    time.sleep(10)
    t = time.time()
    sh(f"docker restart -t 10 {KAFKA_CONTAINER}", timeout=180)
    kafka_ready()
    r.note(f"kafka restarted in {round(time.time() - t, 1)}s")
    return r.finish(p, drained=r.wait_drained(timeout=180))


def scenario_poison(r):
    r.start()
    p = r.produce()
    if r.params["dlq"] and r.params["poison"] != "unrouted":
        return r.finish(p)
    time.sleep(r.params["seconds"] + 10)
    stuck = r.offsets()
    res = r.finish(p, drained=r.wait_drained(timeout=10))
    res["blocked_lag"] = sum(e - stuck["committed"].get(k, 0) for k, e in stuck["end"].items())
    return res


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("scenario", choices=sorted(SCENARIOS))
    ap.add_argument("binary")
    ap.add_argument("--out", default="/tmp/bench/faults/consumoor")
    ap.add_argument("--to", default=None, help="rollout: binary of the replacement pod (default: the same binary)")
    args = ap.parse_args()
    if not ch_ready(30):
        sys.exit("clickhouse is not reachable")
    reset_table()
    r = Run(args.scenario, os.path.abspath(args.binary), args.out)
    s = args.scenario
    try:
        if s in ("sigterm", "sigkill"):
            res = scenario_sigterm(r) if s == "sigterm" else scenario_sigkill(r)
        elif s == "rebalance-term":
            res = scenario_rebalance(r, signal.SIGTERM)
        elif s == "rebalance-kill":
            res = scenario_rebalance(r, signal.SIGKILL)
        elif s == "rebalance-slow":
            res = scenario_rebalance(r, signal.SIGTERM)
        elif s == "rollout":
            res = scenario_rollout(r, os.path.abspath(args.to or args.binary))
        elif s == "ch-down":
            res = scenario_ch_outage(r, ch_stop, ch_start)
        elif s == "ch-hang":
            res = scenario_ch_outage(r, lambda: sh(f"docker pause {CH_CONTAINER}"), lambda: sh(f"docker unpause {CH_CONTAINER}"))
        elif s == "sigterm-ch-down":
            res = scenario_ch_outage(r, ch_stop, ch_start, sigterm_while_down=True)
        elif s == "sigterm-ch-hang":
            res = scenario_ch_outage(
                r, lambda: sh(f"docker pause {CH_CONTAINER}"), lambda: sh(f"docker unpause {CH_CONTAINER}"), sigterm_while_down=True
            )
        elif s == "ch-slow":
            res = scenario_ch_slow(r)
        elif s == "ch-schema":
            res = scenario_ch_schema(r)
        elif s.startswith("ch-reject"):
            res = scenario_ch_reject(r)
        elif s == "kafka-restart":
            res = scenario_kafka_restart(r)
        else:
            res = scenario_poison(r)
    finally:
        for inst in r.instances:
            if inst.proc.poll() is None:
                inst.proc.kill()
        subprocess.run(f"docker unpause {CH_CONTAINER}", shell=True, capture_output=True)
        subprocess.run(f"docker start {CH_CONTAINER}", shell=True, capture_output=True)
        ch_ready()
        reset_table()
        subprocess.run(
            [TOOL, "-mode", "delete", "-topic", ",".join(t for t in (r.topic, r.dlq) if t), "-group", r.group],
            capture_output=True,
        )
    with open(os.path.join(r.out, "result.json"), "w") as f:
        json.dump(res, f, indent=1)
    print(json.dumps(res))


if __name__ == "__main__":
    main()
