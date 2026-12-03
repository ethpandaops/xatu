#!/usr/bin/env python3
"""Prints a Markdown table per component from fault result lines (files of JSON lines).

usage: summary.py results.ndjson...

Each cell lists the value of every run of that scenario and implementation, separated by "/".
"""

import json
import sys
from collections import defaultdict

COLUMNS = {
    "mimicry": ["announced", "fetched", "delivered", "lost", "lost_after_fetch", "lost_before_signal", "duplicated",
                "sink_dropped", "sink_failed", "reconnect_s", "shutdown_s", "exit_code"],
    "cl-mimicry": ["trace_events_sent", "produced", "delivered", "lost", "duplicated", "dropped_metric",
                   "failed_metric", "shutdown_s", "exit_code"],
    "discovery": ["nodes", "stored_nodes", "lost_nodes", "discovered_metric", "stored_records", "records_not_stored",
                  "failed_metric", "dropped_metric", "shutdown_s", "exit_code"],
}


def main():
    runs = defaultdict(list)
    dec = json.JSONDecoder()
    for path in sys.argv[1:]:
        for line in open(path):
            line = line.strip()
            if not line:
                continue
            r, _ = dec.raw_decode(line)
            if "component" in r:
                runs[(r["component"], r["scenario"], r["impl"])].append(r)
    for comp, cols in COLUMNS.items():
        keys = sorted(k for k in runs if k[0] == comp)
        if not keys:
            continue
        print(f"\n### {comp}\n")
        print("| scenario | impl | runs | " + " | ".join(cols) + " |")
        print("|" + " --- |" * (len(cols) + 3))
        for key in keys:
            rs = runs[key]
            cells = ["/".join("-" if r.get(c) is None else str(r.get(c)) for r in rs) for c in cols]
            print(f"| {key[1]} | {key[2]} | {len(rs)} | " + " | ".join(cells) + " |")


if __name__ == "__main__":
    main()
