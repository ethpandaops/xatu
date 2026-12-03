import argparse
import glob
import json
import os
import re

BID = "MEV_RELAY_BID_TRACE_BUILDER_BLOCK_SUBMISSION"
NAMES = ["relay-a", "relay-b", "relay-c", "relay-d", "relay-e", "relay-f", "relay-g"]


def metrics(path):
    out = {}
    for line in open(path):
        if line.startswith("#") or not line.strip():
            continue
        m = re.match(r"^([a-zA-Z_:][a-zA-Z0-9_:]*)(\{[^}]*\})?\s+(\S+)", line)
        if not m:
            continue
        out.setdefault(m.group(1), []).append((m.group(2) or "", float(m.group(3))))
    return out


def total(ms, name, needle=""):
    return int(sum(v for labels, v in ms.get(name, []) if needle in labels))


def parse_kv(items):
    out = {}
    for item in items or []:
        k, v = item.split("=", 1)
        try:
            out[k] = json.loads(v)
        except ValueError:
            out[k] = v
    return out


def detail(run_dir, signal_ms, restart_ms):
    served = {}
    path = os.path.join(run_dir, "served.tsv")
    for line in open(path):
        parts = line.rstrip("\n").split("\t")
        if len(parts) < 5:
            continue
        relay, slot, h, kind, ms = parts
        served[(NAMES[int(relay)], slot, h)] = (kind, int(ms))
    got = {}
    for line in open(os.path.join(run_dir, "sinkdump.tsv")):
        parts = line.rstrip("\n").split("\t")
        if len(parts) < 6 or parts[0] != BID:
            continue
        got[(parts[1], parts[2], parts[3])] = int(parts[4])
    out = {"offered_detail": len(served), "delivered_detail": len(got), "not_offered_but_delivered": len(set(got) - set(served))}
    lost = [k for k in served if k not in got]
    buckets = {}
    for k in lost:
        kind, ms = served[k]
        if signal_ms is None or ms < signal_ms:
            when = "before_signal"
        elif restart_ms is None or ms < restart_ms:
            when = "after_signal"
        else:
            when = "after_restart"
        buckets[f"lost_{when}_{kind}"] = buckets.get(f"lost_{when}_{kind}", 0) + 1
    out["lost_by_phase_kind"] = buckets
    per_relay = {}
    for k in served:
        e = per_relay.setdefault(k[0], {"offered": 0, "delivered": 0})
        e["offered"] += 1
        e["delivered"] += k in got
    out["per_relay"] = per_relay
    dups = {k: c for k, c in got.items() if c > 1}
    out["duplicated_ids"] = len(dups)
    out["duplicate_deliveries"] = sum(c - 1 for c in dups.values())
    dup_kind = {}
    for k in dups:
        kind = served.get(k, ("unknown", 0))[0]
        dup_kind[kind] = dup_kind.get(kind, 0) + dups[k] - 1
    out["duplicates_by_kind"] = dup_kind
    return out, lost, served


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--dir", required=True)
    p.add_argument("--scenario", required=True)
    p.add_argument("--impl", required=True)
    p.add_argument("--relays", type=int, required=True)
    p.add_argument("--exit-code", default="")
    p.add_argument("--shutdown-ms", default="")
    p.add_argument("--variant", default="")
    p.add_argument("--signal-ms", type=int)
    p.add_argument("--restart-ms", type=int)
    p.add_argument("--detail", action="store_true")
    p.add_argument("--locations")
    p.add_argument("--shared", action="store_true")
    p.add_argument("--extra", nargs="*")
    a = p.parse_args()

    mock = json.load(open(os.path.join(a.dir, "mock-final.json")))
    sink = json.load(open(os.path.join(a.dir, "sink-final.json")))
    emitted = emitted_all = dropped = failed = exported_all = api_req = api_fail = 0
    rss = []
    for path in sorted(glob.glob(os.path.join(a.dir, "metrics-final*.txt"))):
        ms = metrics(path)
        emitted += total(ms, "xatu_relay_monitor_decorated_event_total", BID)
        dropped += total(ms, "xatu_processor_items_dropped_total")
        failed += total(ms, "xatu_processor_items_failed_total")
        exported_all += total(ms, "xatu_processor_items_exported_total")
        emitted_all += total(ms, "xatu_relay_monitor_decorated_event_total")
        api_req += total(ms, "xatu_relay_monitor_api_requests_total", "get_bids")
        api_fail += total(ms, "xatu_relay_monitor_api_failures_total", "get_bids")
        rss.append(total(ms, "process_resident_memory_bytes"))
    offered = mock.get("unique_bids_served", 0)
    expected_ids = mock.get("unique_bid_hashes_served", 0) if a.shared else offered
    bid = sink.get("by_name", {}).get(BID, {"events": 0, "unique": 0})
    payload = sink.get("by_name", {}).get("MEV_RELAY_PROPOSER_PAYLOAD_DELIVERED", {"events": 0, "unique": 0})
    delivered = bid["unique"]
    events = bid["events"]
    lost = expected_ids - delivered
    lost_before_emit = offered - emitted
    lost_after_emit = emitted - events
    counted = dropped + failed
    res = {
        "scenario": a.scenario,
        "impl": a.impl,
        "relays": a.relays,
        "variant": a.variant,
        "offered": offered,
        "acked": exported_all,
        "emitted_all": emitted_all,
        "emitted": emitted,
        "delivered": delivered,
        "sink_events": events,
        "duplicated": events - delivered,
        "expected_duplicates": offered - expected_ids,
        "lost": lost,
        "lost_before_emit": lost_before_emit,
        "lost_after_emit": lost_after_emit,
        "dropped": dropped,
        "failed": failed,
        "unaccounted_after_emit": max(0, emitted_all - sink.get("events", 0) - counted),
        "loss_counted": lost <= 0 or (lost_before_emit <= 0 and counted >= lost and emitted_all - sink.get("events", 0) <= counted),
        "api_requests": api_req,
        "api_failures": api_fail,
        "injected": {k: v for k, v in mock.items() if k.startswith("injected_")},
        "exit_code": int(a.exit_code) if a.exit_code not in ("", None) else None,
        "shutdown_ms": int(a.shutdown_ms) if a.shutdown_ms not in ("", None) else None,
        "rss_bytes": rss,
        "payload_events": payload["events"],
        "payload_unique": payload["unique"],
    }
    if a.detail:
        d, lost, served = detail(a.dir, a.signal_ms, a.restart_ms)
        res.update(d)
        if a.locations:
            loc = {}
            for line in open(a.locations):
                parts = line.strip().split("|")
                if len(parts) == 3 and parts[0].endswith(":forward_fill") and parts[1] == "RELAY_MONITOR_BID_TRACE":
                    m = re.search(r'"current_slot"\s*:\s*"?(\d+)', parts[2]) or re.search(r'currentSlot"?\s*:\s*"?(\d+)', parts[2])
                    if m:
                        loc[parts[0].split(":")[0]] = int(m.group(1))
            res["forward_fill_location_at_kill"] = loc
            res["lost_cursor_at_or_below_location"] = sum(
                1 for k in lost if served[k][0] == "cursor" and k[0] in loc and int(k[1]) <= loc[k[0]] and served[k][1] < (a.signal_ms or 0)
            )
    res.update(parse_kv(a.extra))
    line = json.dumps(res, sort_keys=False)
    with open(os.path.join(a.dir, "result.json"), "w") as f:
        f.write(line + "\n")
    print(line)


main()
