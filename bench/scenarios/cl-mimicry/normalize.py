#!/usr/bin/env python3
"""Normalises captured cl-mimicry events for a Go/Rust diff.

Drops fields that legitimately differ between runs or implementations (event ids,
the per-process client id, client version, the wall-clock time stamped on engine API
events) and sorts the events so the output order of concurrent handlers does not matter.

usage: normalize.py events.ndjson > normalized.ndjson
"""

import json
import sys

WALLCLOCK_EVENTS = {"CONSENSUS_ENGINE_API_NEW_PAYLOAD", "CONSENSUS_ENGINE_API_GET_BLOBS"}


def scrub(value):
    if isinstance(value, dict):
        return {k: ("<root>" if k == "root_event_id" else scrub(v)) for k, v in value.items()}
    if isinstance(value, list):
        return [scrub(v) for v in value]
    return value


def normalize(event):
    ev = event.get("event", {})
    ev.pop("id", None)
    if ev.get("name") in WALLCLOCK_EVENTS:
        ev.pop("date_time", None)
    client = event.get("meta", {}).get("client", {})
    for key in ("id", "version"):
        client.pop(key, None)
    return scrub(event)


def main():
    out = []
    with open(sys.argv[1]) as f:
        for line in f:
            line = line.strip()
            if line:
                out.append(json.dumps(normalize(json.loads(line)), sort_keys=True))
    out.sort()
    sys.stdout.write("\n".join(out) + ("\n" if out else ""))


if __name__ == "__main__":
    main()
