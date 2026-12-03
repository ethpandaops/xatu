#!/usr/bin/env bash
set -euo pipefail
exec python3 - "${1:-60}" "${2:-}" <<'PY'
import json, sys, time, urllib.request

MOCK = "http://127.0.0.1:26110"
SINK = "http://127.0.0.1:26130"
METRICS = "http://127.0.0.1:26140/metrics"
RELAYS, FETCHES_PER_SLOT = 7, 4
REQUESTS_PER_SECOND = RELAYS * FETCHES_PER_SLOT
STEP_S = 3.0
SAMPLE_S = 0.25
BACKLOG_GROWTH = 0.05
SURGE_BACKLOG = 120000
START_BIDS, MIN_BIDS, MAX_BIDS = 1200, 150, 14000


def call(url, method="GET"):
    req = urllib.request.Request(url, method=method)
    with urllib.request.urlopen(req, timeout=10) as r:
        body = r.read()
    return json.loads(body) if body.strip() else {}


def dropped():
    with urllib.request.urlopen(METRICS, timeout=10) as r:
        lines = r.read().decode().splitlines()
    return int(sum(float(l.rsplit(" ", 1)[1]) for l in lines if "items_dropped_total{" in l))


def set_load(bids):
    call(f"{MOCK}/mock/mode?bids=100&load={bids}", "POST")


def served():
    return call(f"{MOCK}/mock/stats").get("bids_served", 0)


def delivered():
    return call(f"{SINK}/count")["events"]


TIMING = (
    "Latency = sink receive time minus event.date_time, which relay-monitor sets to the time it sent the relay "
    "request (plus NTP drift), so it includes the relay response transfer, JSON decoding, event building, sink "
    "queueing and export."
)

secs = float(sys.argv[1])
call(f"{SINK}/reset", "POST")

if sys.argv[2]:
    bids = max(1, round(float(sys.argv[2]) / REQUESTS_PER_SECOND))
    first_offered, first_dropped = served(), dropped()
    set_load(bids)
    time.sleep(secs)
    stats = call(f"{SINK}/stats")
    offered_total = served() - first_offered
    set_load(0)
    dropped_total = dropped() - first_dropped
    events = int(stats["events"])
    print(json.dumps({
        "events": events,
        "throughput_eps": round(events / secs, 1),
        "latency_ms": stats["latency_ms"],
        "dropped": dropped_total,
        "offered_eps": bids * REQUESTS_PER_SECOND,
        "served": offered_total,
        "notes": (
            f"Fixed rate: {RELAYS} mock relays x {FETCHES_PER_SLOT} fetches per 1s slot ({REQUESTS_PER_SECOND} relay requests/s), each returning {bids} unique "
            f"bid traces, i.e. {bids * REQUESTS_PER_SECOND} bids/s offered for {secs:.0f}s ({offered_total} bids "
            f"served, including the relay-monitor's own consistency fetches). throughput_eps = events received by "
            f"the sink in the window / window length; dropped = increase of the component's items_dropped_total. "
            + TIMING
        ),
    }))
    sys.exit(0)

bids = START_BIDS
set_load(bids)
start = time.monotonic()
deadline = start + secs
first_offered = served()
first_dropped = dropped()
prev_offered, prev_events = first_offered, 0
history = []
prev_min_backlog = None
growth = 1.5
peak = 0.0
steps = []
while time.monotonic() < deadline:
    step_start = time.monotonic()
    step_end = min(step_start + STEP_S, deadline)
    min_backlog = start_backlog = None
    surge = False
    while True:
        time.sleep(max(0.0, min(SAMPLE_S, step_end - time.monotonic())))
        offered, events = served(), delivered()
        now = time.monotonic()
        history.append((now, events))
        while len(history) > 2 and history[1][0] <= now - STEP_S:
            history.pop(0)
        backlog = offered - first_offered - events
        start_backlog = backlog if start_backlog is None else start_backlog
        min_backlog = backlog if min_backlog is None else min(min_backlog, backlog)
        surge = backlog - start_backlog > SURGE_BACKLOG
        if surge or now >= step_end:
            break
    step_s = now - step_start
    d_offered = offered - prev_offered
    if step_s >= STEP_S:
        peak = max(peak, (events - prev_events) / step_s)
    prev_offered, prev_events = offered, events
    falling_behind = surge or (
        prev_min_backlog is not None and min_backlog - prev_min_backlog > BACKLOG_GROWTH * d_offered
    )
    prev_min_backlog = min_backlog
    if falling_behind:
        growth = 1.1
        rate = (history[-1][1] - history[0][1]) / max(history[-1][0] - history[0][0], SAMPLE_S)
        bids = max(MIN_BIDS, bids * 7 // 10, int(rate / REQUESTS_PER_SECOND * 0.85))
    else:
        bids = min(MAX_BIDS, int(bids * growth))
    steps.append(bids)
    set_load(bids)

stats = call(f"{SINK}/stats")
offered_total = served() - first_offered
set_load(0)
dropped_total = dropped() - first_dropped
events = int(stats["events"])
print(json.dumps({
    "events": events,
    "throughput_eps": round(events / secs, 1),
    "latency_ms": stats["latency_ms"],
    "dropped": dropped_total,
    "notes": (
        f"Slot time 1s, {RELAYS} mock relays, bid traces fetched 250ms, 500ms, 750ms and 1s into every slot "
        f"({REQUESTS_PER_SECOND} relay requests/s), each request returning N unique bid traces. N is adapted every 3s "
        f"(start {START_BIDS}, cap "
        f"{MAX_BIDS}): backlog = bids served by the relays minus events received by the sink, sampled every 250ms; "
        "while the step's minimum backlog grows by no more than 5% of the step's served bids N grows x1.5 (x1.1 "
        "after the first back-off), otherwise (or as soon as the backlog grows by more than 120000 within a step, well before the 400000-item sink queue can overflow) N drops to 85% of the rate delivered over the last 3s, but to no less than 70% of N, so the offered load "
        f"tracks the maximum rate the component sustains without falling behind (N per step: {steps}; "
        f"{offered_total} bids served; items_dropped_total +{dropped_total}; best 3s window {peak:.0f} events/s). "
        "Every new bid becomes one MEV_RELAY_BID_TRACE_BUILDER_BLOCK_SUBMISSION "
        "event shipped by the http sink (async, queue 400000, 4 workers, batches of 2000) to the bench sink; throughput_eps = "
        "events received by the sink in the window / window length. "
        + TIMING
    ),
}))
PY
