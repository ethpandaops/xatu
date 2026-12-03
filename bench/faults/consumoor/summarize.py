#!/usr/bin/env python3
"""Aggregates run.py result lines (results.jsonl) into a Markdown table per scenario and implementation."""

import json
import os
import sys
from collections import defaultdict


def impl(binary):
    return os.path.basename(binary).removeprefix("xatu-")


def span(values):
    values = [v for v in values if v is not None]
    if not values:
        return "-"
    lo, hi = min(values), max(values)
    return f"{lo}" if lo == hi else f"{lo}–{hi}"


def main():
    path = sys.argv[1] if len(sys.argv) > 1 else "/tmp/bench/faults/consumoor/results.jsonl"
    groups = defaultdict(list)
    order = []
    errors = defaultdict(int)
    with open(path) as f:
        for line in f:
            r = json.loads(line)
            key = (r["scenario"], impl(r["binary"]))
            if key not in groups:
                order.append(key)
            if r.get("error"):
                errors[key] += 1
                groups[key]
                continue
            groups[key].append(r)
    print(
        "| scenario | impl | runs | produced | committed | committed past CH | delivered | DLQ (valid) | lost | pending | dup rows | "
        "drained | lost counted | rejected metric / DLQ+dropped | shutdown s | exit | max RSS MB |"
    )
    print("|" + "---|" * 17)
    for key in sorted(order):
        rs = groups[key]
        if not rs:
            print(f"| {key[0]} | {key[1]} | 0 ({errors[key]} errors) |" + " |" * 14)
            continue
        cnd = [sum(s["committed_not_durable"] for s in r["committed_snapshots"].values()) for r in rs]
        lost = [r["lost"] for r in rs]
        counted = []
        rejected = []
        for r in rs:
            m = r["metrics"]
            rej = sum(v for k, v in m.items() if k.startswith("xatu_consumoor_messages_rejected_total"))
            rejected.append(f"{rej}/{r['dlq_total'] + r.get('poison_dropped', 0)}")
            counted.append("n/a" if r["lost"] == 0 else ("yes" if rej + m.get("xatu_consumoor_write_errors_total", 0) >= r["lost"] else "no"))
        shutdown = [i["shutdown_s"] for r in rs for i in r["instances"] if i["exit_code"] != -9]
        exits = sorted({i["exit_code"] for r in rs for i in r["instances"]})
        rss = [i["max_rss_mb"] for r in rs for i in r["instances"]]
        print(
            f"| {key[0]} | {key[1]} | {len(rs)}{f' (+{errors[key]} errors)' if errors[key] else ''} "
            f"| {span([r['produced'] for r in rs])} | {span([r['produced'] - r.get('pending_uncommitted', 0) for r in rs])} | {span(cnd)} | {span([r['delivered'] for r in rs])} "
            f"| {span([r['dlq_total'] for r in rs])} ({span([r['dlq_valid'] for r in rs])}) | {span(lost)} "
            f"| {span([r.get('pending_uncommitted') for r in rs])} | {span([r['dup_rows'] for r in rs])} | {sum(r['drained'] for r in rs)}/{len(rs)} "
            f"| {','.join(sorted(set(counted)))} | {', '.join(rejected)} | {span(shutdown)} | {exits} | {span(rss)} |"
        )


if __name__ == "__main__":
    main()
