#!/usr/bin/env python3
import json
import math
import os
import subprocess
import sys
import threading
import time
import urllib.request

MOCK = "http://127.0.0.1:19132"
SINK = "http://127.0.0.1:19133"
NETWORK_ID = "7011893082"
SLOTS_PER_EPOCH = 32
REFRESH_DELAY = 3
PSQL = ["docker", "exec", "-i", "xatu-postgres", "psql", "-q", "-At", "-U", "user", "-d", "xatu"]


def get(url):
    with urllib.request.urlopen(url, timeout=10) as r:
        return json.load(r)


def set_finalized(epoch):
    urllib.request.urlopen(urllib.request.Request(f"{MOCK}/mock/finalized?epoch={epoch}", method="POST"), timeout=10)


def blocks_fetched():
    with urllib.request.urlopen("http://127.0.0.1:19134/metrics", timeout=10) as r:
        return sum(float(line.split()[-1]) for line in r.read().decode().splitlines()
                   if line.startswith("xatu_cannon_ethereum_blocks_fetched_total"))


def min_location():
    out = subprocess.run(PSQL + ["-c", "SELECT min((value::json->'backfillingCheckpointMarker'->>'finalizedEpoch')::bigint) "
                                 f"FROM cannon_location WHERE network_id = '{NETWORK_ID}';"],
                         check=True, capture_output=True, text=True).stdout
    return int(out.strip())


def main():
    duration, rate = float(sys.argv[1]), float(sys.argv[2])
    info = get(f"{MOCK}/mock/info")
    genesis, start_epoch = info["genesis_time"], info["finalized_epoch"]
    epoch_s = info.get("seconds_per_slot", 1) * SLOTS_PER_EPOCH

    def boundary(k):
        return genesis + (first + k) * epoch_s

    first = math.floor((time.time() - genesis) / epoch_s) + 1
    t0 = boundary(0) + REFRESH_DELAY - 0.5
    time.sleep(max(0.0, t0 - time.time()))

    stop = threading.Event()
    target = [start_epoch]

    def advance():
        while not stop.wait(0.1):
            epoch = start_epoch + math.floor(rate * (time.time() - t0) / SLOTS_PER_EPOCH + 1e-9)
            if epoch > target[0]:
                set_finalized(epoch)
                target[0] = epoch

    driver = threading.Thread(target=advance, daemon=True)
    driver.start()

    samples = []
    k = 1
    while boundary(k) + REFRESH_DELAY - 1 <= t0 + duration:
        time.sleep(max(0.0, boundary(k) + REFRESH_DELAY - 1 - time.time()))
        samples.append({"t": time.time(), "finalized": target[0], "location": min_location(),
                        "events": get(f"{SINK}/stats")["events"], "fetched": blocks_fetched()})
        k += 1
    stop.set()
    driver.join()

    a, b = samples[0], samples[-1]
    cycles = len(samples) - 1
    elapsed = b["t"] - a["t"]
    lag = [(s["finalized"] - s["location"]) * SLOTS_PER_EPOCH for s in samples]
    achieved = (b["location"] - a["location"]) * SLOTS_PER_EPOCH / elapsed if cycles else 0
    events = b["events"] - a["events"]
    derivers = ("every Deneb deriver on (including beaconValidators and attestationReward, 100k validators)"
                if os.environ.get("CANNON_BENCH_ALL_DERIVERS") == "true" else "the 19 backfill-scenario derivers")
    print(json.dumps({
        "events": events,
        "throughput_eps": achieved,
        "events_per_s": events / elapsed if cycles else 0,
        "offered_slots_per_s": rate,
        "blocks_fetched_per_s": (b["fetched"] - a["fetched"]) / elapsed if cycles else 0,
        "head_lag_slots": lag,
        "head_lag_growth_slots": lag[-1] - lag[0],
        "notes": (f"follow head: the mock's finalized checkpoint advances {rate:g} slots/s from epoch {start_epoch} while "
                  f"cannon follows head with {derivers}. throughput_eps is the slot rate the slowest deriver sustained, measured between "
                  f"{len(samples)} samples taken 1 s before each of cannon's per-epoch finality refreshes; head_lag_slots "
                  "is finalized minus the slowest deriver's location at those samples."),
    }))


if __name__ == "__main__":
    main()
