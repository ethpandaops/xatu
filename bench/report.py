#!/usr/bin/env python3
import argparse
import json
import statistics
from collections import defaultdict
from pathlib import Path


def median(values):
    values = [v for v in values if v is not None]
    return statistics.median(values) if values else None


def get(run, *path):
    cur = run
    for key in path:
        if not isinstance(cur, dict) or key not in cur:
            return None
        cur = cur[key]
    return cur


METRICS = [
    ("Startup (s)", ("startup_s",), "{:.2f}"),
    ("Idle CPU (% of a core)", ("idle", "cpu_pct_avg"), "{:.2f}"),
    ("Idle RSS (MiB)", ("idle", "rss_mb_avg"), "{:.1f}"),
    ("Load CPU (% of a core)", ("load", "cpu_pct_avg"), "{:.0f}"),
    ("Load RSS avg / max (MiB)", None, None),
    ("Throughput (events/s)", ("load_result", "throughput_eps"), "{:,.0f}"),
    ("CPU-seconds per 1k events", None, None),
    ("Latency p50 / p99 (ms)", None, None),
]


def cell(runs, label, path, fmt):
    if label == "Load RSS avg / max (MiB)":
        avg, mx = median([get(r, "load", "rss_mb_avg") for r in runs]), median([get(r, "load", "rss_mb_max") for r in runs])
        return "n/a" if avg is None else f"{avg:.0f} / {mx:.0f}"
    if label == "Latency p50 / p99 (ms)":
        p50 = median([get(r, "load_result", "latency_ms", "p50") for r in runs])
        p99 = median([get(r, "load_result", "latency_ms", "p99") for r in runs])
        return "n/a" if p50 is None else f"{p50:.1f} / {p99:.1f}"
    if label == "CPU-seconds per 1k events":
        vals = []
        for r in runs:
            cpu, eps = get(r, "load", "cpu_pct_avg"), get(r, "load_result", "throughput_eps")
            if cpu is not None and eps:
                vals.append(cpu / 100 / eps * 1000)
        v = median(vals)
        return "n/a" if v is None else f"{v:.3f}"
    v = median([get(r, *path) for r in runs])
    return "n/a" if v is None else fmt.format(v)


def ratio(go, rust):
    try:
        g = float(go.split(" / ")[0].replace(",", ""))
        r = float(rust.split(" / ")[0].replace(",", ""))
    except ValueError:
        return ""
    if g == 0 or r == 0:
        return ""
    return f"{r / g:.2f}x"


def main():
    p = argparse.ArgumentParser()
    p.add_argument("results", nargs="+")
    p.add_argument("--sizes")
    args = p.parse_args()

    runs = []
    for path in args.results:
        runs.extend(json.loads(Path(path).read_text()))
    by = defaultdict(lambda: defaultdict(list))
    for r in runs:
        if "error" not in r:
            by[r["component"]][r["impl"]].append(r)

    out = []
    for component, impls in by.items():
        out.append(f"### {component}\n")
        out.append("| Metric | Go | Rust | Rust/Go |")
        out.append("| --- | ---: | ---: | ---: |")
        for label, path, fmt in METRICS:
            g = cell(impls.get("go", []), label, path, fmt)
            r = cell(impls.get("rust", []), label, path, fmt)
            out.append(f"| {label} | {g} | {r} | {ratio(g, r)} |")
        notes = get(impls.get("rust", [{}])[0], "load_result", "notes")
        if notes:
            out.append(f"\nLoad: {notes}")
        out.append("")
    errors = [r for r in runs if "error" in r]
    for r in errors:
        out.append(f"- {r['component']} ({r['impl']}) failed: {r['error']}")
    if args.sizes:
        s = json.loads(Path(args.sizes).read_text())
        out.append("### Binary and image size\n")
        out.append("| | Go | Rust |")
        out.append("| --- | ---: | ---: |")
        out.append(f"| Binary (MiB) | {s['binary_bytes']['go'] / 2**20:.1f} | {s['binary_bytes']['rust'] / 2**20:.1f} |")
        out.append(f"| Image, distroless/cc (MiB) | {s['image_bytes']['go'] / 2**20:.1f} | {s['image_bytes']['rust'] / 2**20:.1f} |")
    print("\n".join(out))


if __name__ == "__main__":
    main()
