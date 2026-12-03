#!/usr/bin/env python3
import collections
import json
import sys

EXTRA = (
    "resubscribe_s",
    "resubscribed_after_restart_s",
    "resubscribed_after_503_s",
    "resubscribed_after_heal_s",
    "ready_after_beacon_up_s",
    "restart_to_subscribed_s",
    "rss_max_mb",
)


def span(values):
    values = [v for v in values if v is not None]
    if not values:
        return "-"
    lo, hi = min(values), max(values)
    fmt = (lambda v: f"{v:g}") if any(isinstance(v, float) for v in values) else str
    return fmt(lo) if lo == hi else f"{fmt(lo)}–{fmt(hi)}"


def main():
    runs = collections.defaultdict(list)
    order = []
    for path in sys.argv[1:]:
        for line in open(path):
            r = json.loads(line)
            if "case" not in r or "produced" not in r:
                continue
            key = (r["case"], r["impl"])
            if key not in runs:
                order.append(key)
            runs[key].append(r)
    print("| case | impl | runs | produced | delivered (unique) | lost | duplicated | loss in metrics | dropped+failed | exit | shutdown s | other |")
    print("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |")
    for key in order:
        rs = runs[key]
        counted = {r["loss_counted"] for r in rs}
        loss_counted = "yes" if counted == {True} else "no" if counted == {False} else "partly"
        if all(r["lost"] <= 0 for r in rs):
            loss_counted = "n/a"
        metric = [r["metrics_delta"].get("xatu_processor_items_dropped_total", 0) + r["metrics_delta"].get("xatu_processor_items_failed_total", 0) for r in rs]
        extra = []
        for k in EXTRA:
            vals = [r.get(k) for r in rs if k in r]
            if vals:
                flat = [x for v in vals for x in (v if isinstance(v, list) else [v])]
                extra.append(f"{k} {span(flat)}")
        others = collections.defaultdict(list)
        for r in rs:
            for n, c in r.get("other_events", {}).items():
                others[n.replace("BEACON_API_ETH_", "").replace("_V2", "")].append(c)
        extra += [f"{n} {span(v)}" for n, v in sorted(others.items())]
        print(
            f"| {key[0]} | {key[1]} | {len(rs)} | {span([r['produced'] for r in rs])} | {span([r['unique'] for r in rs])} "
            f"| {span([r['lost'] for r in rs])} | {span([r['duplicated'] for r in rs])} | {loss_counted} | {span(metric)} "
            f"| {span([r.get('exit_code') for r in rs])} | {span([r.get('shutdown_s') for r in rs])} | {'; '.join(extra)} |"
        )


if __name__ == "__main__":
    main()
