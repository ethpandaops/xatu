#!/usr/bin/env python3
import argparse
import json
import os
import re
import signal
import subprocess
import sys
import time
import urllib.error
import urllib.request
from collections import Counter, defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

from run import sh, wait_ready  # noqa: E402

from config import go as go_config  # noqa: E402

PATHS = ["/metrics", "/", "/healthz", "/readyz", "/livez", "/health", "/debug/pprof/"]
RUNTIME_PREFIXES = ("go_", "promhttp_", "process_")
SAMPLE = re.compile(r"^([a-zA-Z_:][a-zA-Z0-9_:]*)(\{(.*)\})?\s+(\S+)")
LABEL = re.compile(r'([a-zA-Z_][a-zA-Z0-9_]*)="((?:[^"\\]|\\.)*)"')


def url(addr):
    host, _, port = addr.rpartition(":")
    return f"http://{host if host and host != '0.0.0.0' else '127.0.0.1'}:{port}"


def get(u):
    try:
        with urllib.request.urlopen(u, timeout=5) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, ""
    except OSError as e:
        return f"error: {e.__class__.__name__}", ""


def parse_metrics(text):
    fams = {}
    types, helps = {}, {}
    for line in text.splitlines():
        if line.startswith("# HELP "):
            name, _, h = line[7:].partition(" ")
            helps[name] = h
        elif line.startswith("# TYPE "):
            name, _, t = line[7:].partition(" ")
            types[name] = t.strip()
        elif line and not line.startswith("#"):
            m = SAMPLE.match(line)
            if not m:
                continue
            sample, labels = m.group(1), dict(LABEL.findall(m.group(3) or ""))
            base = sample
            for suffix in ("_bucket", "_sum", "_count"):
                if sample.endswith(suffix) and types.get(sample[: -len(suffix)]) in ("histogram", "summary"):
                    base = sample[: -len(suffix)]
            fam = fams.setdefault(base, {"labels": set(), "buckets": set(), "label_values": defaultdict(set)})
            for k, v in labels.items():
                if k == "le":
                    fam["buckets"].add(v)
                elif k != "quantile":
                    fam["labels"].add(k)
                    fam["label_values"][k].add(v)
    for name, fam in fams.items():
        fam["type"] = types.get(name, "untyped")
        fam["help"] = helps.get(name, "")
    return fams


def le_key(v):
    return float("inf") if v == "+Inf" else float(v)


def compare_metrics(g, r):
    out = []
    names = set(g) | set(r)
    for n in sorted(names):
        if n.startswith(RUNTIME_PREFIXES):
            continue
        if n not in r:
            out.append(f"missing in Rust: {n} ({g[n]['type']}, labels {sorted(g[n]['labels'])})")
            continue
        if n not in g:
            out.append(f"extra in Rust: {n} ({r[n]['type']}, labels {sorted(r[n]['labels'])})")
            continue
        a, b = g[n], r[n]
        if a["type"] != b["type"]:
            out.append(f"type differs: {n}: go={a['type']} rust={b['type']}")
        if a["labels"] != b["labels"]:
            out.append(f"labels differ: {n}: go={sorted(a['labels'])} rust={sorted(b['labels'])}")
        if a["buckets"] and sorted(a["buckets"], key=le_key) != sorted(b["buckets"], key=le_key):
            out.append(f"buckets differ: {n}: go={sorted(a['buckets'], key=le_key)} rust={sorted(b['buckets'], key=le_key)}")
        if a["help"] != b["help"]:
            out.append(f"help differs: {n}: go={a['help']!r} rust={b['help']!r}")
        for label in sorted(a["labels"] & b["labels"]):
            missing = a["label_values"][label] - b["label_values"][label]
            if missing and len(a["label_values"][label]) <= 50:
                out.append(f"label values only in Go: {n}{{{label}}}: {sorted(missing)[:10]}")
    runtime = sorted(n for n in names if n.startswith(RUNTIME_PREFIXES))
    return out, runtime, {n: sorted(n2 for n2 in runtime if n2 in s) for n, s in (("go", g), ("rust", r))}


def parse_logs(path):
    msgs = defaultdict(lambda: {"count": 0, "keys": Counter(), "levels": Counter()})
    other = []
    for line in Path(path).read_text(errors="replace").splitlines():
        try:
            rec = json.loads(line)
        except json.JSONDecodeError:
            if line.strip():
                other.append(line[:200])
            continue
        if not isinstance(rec, dict):
            continue
        key = re.sub(r"\d+", "N", str(rec.get("msg", "")))
        m = msgs[key]
        m["count"] += 1
        m["levels"][rec.get("level")] += 1
        m["keys"].update(k for k in rec if k not in ("time", "msg", "level"))
    return msgs, other


def compare_logs(g, r):
    out = []
    for key in sorted(set(g) | set(r), key=lambda k: -(g.get(k, {}).get("count", 0))):
        if key not in r:
            out.append(f"only in Go ({g[key]['count']}x, {dict(g[key]['levels'])}): {key[:150]}")
        elif key not in g:
            out.append(f"only in Rust ({r[key]['count']}x, {dict(r[key]['levels'])}): {key[:150]}")
        else:
            gk, rk = set(g[key]["keys"]), set(r[key]["keys"])
            if gk != rk:
                out.append(f"fields differ for {key[:100]!r}: go-only={sorted(gk - rk)} rust-only={sorted(rk - gk)}")
            if set(g[key]["levels"]) != set(r[key]["levels"]):
                out.append(f"level differs for {key[:100]!r}: go={dict(g[key]['levels'])} rust={dict(r[key]['levels'])}")
    return out


def run_impl(component, impl, binary, effective, args, outdir):
    scenario = HERE.parent / "scenarios" / component
    log_path = outdir / f"{component}-{impl}.log"
    result = {}
    sh(scenario, "up.sh", timeout=900)
    try:
        with open(log_path, "w") as log:
            proc = subprocess.Popen([str(binary), component, "--config", "config.yaml"], cwd=scenario,
                                    stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
            try:
                wait_ready(scenario, proc, 180)
                sh(scenario, "idle.sh", timeout=120)
                time.sleep(args.idle)
                for key in ("metricsAddr", "probeAddr", "pprofAddr"):
                    addr = effective.get(key)
                    if addr:
                        result[f"endpoints {key}"] = {p: get(url(addr) + p)[0] for p in PATHS}
                sh(scenario, "load.sh", args.load, timeout=args.load + 900, capture=True)
                status, text = get(url(effective["metricsAddr"]) + "/metrics")
                result["metrics_status"] = status
                (outdir / f"{component}-{impl}.metrics").write_text(text)
                result["metrics"] = parse_metrics(text)
            finally:
                if proc.poll() is None:
                    os.killpg(proc.pid, signal.SIGTERM)
                    try:
                        proc.wait(timeout=30)
                    except subprocess.TimeoutExpired:
                        os.killpg(proc.pid, signal.SIGKILL)
                result["exit_code"] = proc.wait()
    finally:
        sh(scenario, "down.sh", timeout=300)
    result["logs"] = parse_logs(log_path)
    return result


def main():
    p = argparse.ArgumentParser()
    p.add_argument("component")
    p.add_argument("--go-bin", default="/tmp/bin/xatu-go")
    p.add_argument("--rust-bin", default=str(HERE.parent.parent / "target/release/xatu"))
    p.add_argument("--idle", type=int, default=5)
    p.add_argument("--load", type=int, default=20)
    p.add_argument("--out", default="/tmp/bench/parity")
    args = p.parse_args()

    scenario = HERE.parent / "scenarios" / args.component
    bins = {"go": args.go_bin, "rust": args.rust_bin}
    if (scenario / "bin.json").exists():
        bins.update(json.loads((scenario / "bin.json").read_text()))
    effective = go_config(args.component, str(scenario / "config.yaml"))["effective"]
    outdir = Path(args.out) / args.component
    outdir.mkdir(parents=True, exist_ok=True)
    res = {impl: run_impl(args.component, impl, bins[impl], effective, args, outdir) for impl in ("go", "rust")}

    print(f"## {args.component} runtime parity")
    for key in sorted(k for k in res["go"] if k.startswith("endpoints")):
        g, r = res["go"][key], res["rust"].get(key, {})
        for path in PATHS:
            if g.get(path) != r.get(path):
                print(f"  endpoint {key.split()[1]}{path}: go={g.get(path)} rust={r.get(path)}")
    print(f"  shutdown exit code: go={res['go']['exit_code']} rust={res['rust']['exit_code']}")
    metric_diffs, runtime, present = compare_metrics(res["go"]["metrics"], res["rust"]["metrics"])
    print(f"  metrics: {len(metric_diffs)} differences (runtime families excluded: go={len(present['go'])}, rust={len(present['rust'])})")
    for line in metric_diffs:
        print(f"    {line}")
    log_diffs = compare_logs(res["go"]["logs"][0], res["rust"]["logs"][0])
    print(f"  logs: {len(log_diffs)} differences; non-JSON lines go={len(res['go']['logs'][1])} rust={len(res['rust']['logs'][1])}")
    for line in log_diffs:
        print(f"    {line}")
    for impl in ("go", "rust"):
        for line in res[impl]["logs"][1][:5]:
            print(f"    non-JSON {impl}: {line}")


if __name__ == "__main__":
    main()
