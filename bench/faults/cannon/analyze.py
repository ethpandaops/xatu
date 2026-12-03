#!/usr/bin/env python3
"""Compares a capsink event file with a baseline one and prints a JSON summary.

usage: analyze.py BASELINE RUN [LOCATIONS]

missing and duplicated count events by content; missing_slots and duplicated_slots count the distinct
(event name, slot) pairs, or (event name, epoch) for epoch-level events, with a missing or duplicated event.
LOCATIONS is a `type finalized backfill` snapshot taken when the cannon was killed: every baseline event of an
epoch a deriver had already checkpointed must be in RUN at that point, and ahead_of_sink counts those that were not.
"""
import collections
import json
import sys

DERIVER = {"BEACON_API_ETH_V2_BEACON_BLOCK_V2": "BEACON_API_ETH_V2_BEACON_BLOCK"}


def load(path):
    events = collections.Counter()
    for line in open(path):
        parts = line.split()
        if len(parts) == 4:
            events[tuple(parts)] += 1
    return events


def unit(key):
    name, epoch, slot, _ = key
    return (name, slot if slot != "-" else "e" + epoch)


def checkpointed(path):
    done = {}
    for line in open(path):
        parts = line.split()
        if len(parts) >= 3 and parts[2] != "":
            done[parts[0]] = (int(parts[2]), int(parts[1]))
    return done


def main():
    base, run = load(sys.argv[1]), load(sys.argv[2])
    missing = base - run
    extra = run - base
    duplicated = collections.Counter({k: c for k, c in extra.items() if k in base})
    unexpected = collections.Counter({k: c for k, c in extra.items() if k not in base})
    out = {
        "expected": sum(base.values()),
        "delivered": sum(run.values()),
        "missing": sum(missing.values()),
        "duplicated": sum(duplicated.values()),
        "unexpected": sum(unexpected.values()),
        "missing_slots": len({unit(k) for k in missing}),
        "duplicated_slots": len({unit(k) for k in duplicated}),
    }
    by_name = collections.Counter()
    for k, c in missing.items():
        by_name[k[0]] += c
    if by_name:
        out["missing_by_event"] = dict(by_name.most_common())
    if len(sys.argv) > 3:
        done = checkpointed(sys.argv[3])
        ahead = 0
        for k, c in base.items():
            deriver = DERIVER.get(k[0], k[0])
            if deriver not in done or k[1] == "-":
                continue
            backfill, finalized = done[deriver]
            epoch = int(k[1])
            if backfill <= epoch <= finalized and run[k] < c:
                ahead += c - run[k]
        out["ahead_of_sink"] = ahead
    print(json.dumps(out))


main()
