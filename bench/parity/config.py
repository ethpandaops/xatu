#!/usr/bin/env python3
import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

import yaml

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
CRATES = {
    "server": "xatu-server",
    "sentry": "xatu-sentry",
    "cannon": "xatu-cannon",
    "mimicry": "xatu-mimicry",
    "discovery": "xatu-discovery",
    "relay-monitor": "xatu-relay-monitor",
    "consumoor": "xatu-consumoor",
    "cl-mimicry": "xatu-cl-mimicry",
    "run": "xatu-run",
}
GO_DURATION = re.compile(r"^(-?)((?:\d+(?:\.\d+)?(?:ns|us|µs|ms|s|m|h))+)$")
UNITS = {"ns": 1e-9, "us": 1e-6, "µs": 1e-6, "ms": 1e-3, "s": 1.0, "m": 60.0, "h": 3600.0}
ENV = dict(os.environ, GOLANG_PROTOBUF_REGISTRATION_CONFLICT="warn")


def go(component, path):
    cmd = ["/tmp/bin/goconfig-clmimicry", path] if component == "cl-mimicry" else ["/tmp/bin/goconfig", component, path]
    res = subprocess.run(cmd, capture_output=True, text=True, env=ENV)
    if res.returncode != 0:
        raise RuntimeError(f"go dumper failed: {res.stderr.strip()[-2000:]}")
    return json.loads(res.stdout)


def rust(component, path):
    cmd = ["cargo", "run", "-q", "-p", CRATES[component], "--example", "parity_config", "--", os.path.abspath(path)]
    res = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    if res.returncode != 0:
        raise RuntimeError(f"rust parity_config failed: {res.stderr.strip()[-2000:]}")
    return json.loads(res.stdout)


def seconds(text):
    m = GO_DURATION.match(text)
    if not m:
        return None
    total = sum(float(v) * UNITS[u] for v, u in re.findall(r"(\d+(?:\.\d+)?)(ns|us|µs|ms|s|m|h)", m.group(2)))
    return -total if m.group(1) else total


def normalise(v):
    if isinstance(v, dict):
        return {k: normalise(x) for k, x in v.items()}
    if isinstance(v, list):
        return [normalise(x) for x in v]
    if isinstance(v, str):
        s = seconds(v)
        return {"__duration_s": round(s, 9)} if s is not None else v
    if isinstance(v, bool) or v is None:
        return v
    if isinstance(v, (int, float)):
        return float(v)
    return v


def empty(v):
    return v is None or v == [] or v == {} or v == ""


def diff(a, b, path="", out=None):
    out = [] if out is None else out
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            p = f"{path}.{k}" if path else k
            if k not in b:
                if not empty(a[k]):
                    out.append(("go-only", p, a[k], None))
            elif k not in a:
                if not empty(b[k]):
                    out.append(("rust-only", p, None, b[k]))
            else:
                diff(a[k], b[k], p, out)
    elif isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for i, (x, y) in enumerate(zip(a, b)):
            diff(x, y, f"{path}[{i}]", out)
    elif not (a == b or (empty(a) and empty(b))):
        out.append(("value", path, a, b))
    return out


def known_to_go(effective, ignored_path):
    cur = effective
    for part in ignored_path.split("."):
        if part == "?":
            continue
        if isinstance(cur, list) and part.isdigit() and int(part) < len(cur):
            cur = cur[int(part)]
        elif isinstance(cur, dict) and part in cur:
            cur = cur[part]
        else:
            return False
    return True


def compare(component, path, label):
    g, r = go(component, path), rust(component, path)
    diffs = diff(normalise(g["effective"]), normalise(r["effective"]))
    ignored = [k for k in r.get("ignored", []) if known_to_go(g["effective"], k)]
    return {"label": label, "config": str(path), "ignored_by_rust": ignored, "diffs": diffs}


def show(v):
    if isinstance(v, dict) and set(v) == {"__duration_s"}:
        return f"{v['__duration_s']}s"
    text = json.dumps(v)
    return text if len(text) <= 80 else text[:77] + "..."


def main():
    p = argparse.ArgumentParser()
    p.add_argument("component", choices=sorted(CRATES))
    p.add_argument("configs", nargs="+", help="configs to compare; the first one is also expanded to every key")
    p.add_argument("--json", action="store_true")
    args = p.parse_args()

    reports = [compare(args.component, c, "as given") for c in args.configs]
    full = go(args.component, args.configs[0])["effective"]
    with tempfile.NamedTemporaryFile("w", suffix=".yaml", delete=False) as f:
        yaml.safe_dump(full, f, sort_keys=True)
    reports.append(compare(args.component, f.name, f"every key (expanded from {args.configs[0]})"))

    if args.json:
        json.dump(reports, sys.stdout, indent=2, default=str)
        return
    gaps = 0
    for rep in reports:
        print(f"## {args.component}: {rep['label']} ({rep['config']})")
        for key in rep["ignored_by_rust"]:
            print(f"  IGNORED by Rust: {key}")
            gaps += 1
        for kind, path, gv, rv in rep["diffs"]:
            print(f"  {kind:9} {path}: go={show(gv)} rust={show(rv)}")
            gaps += 1
        if not rep["ignored_by_rust"] and not rep["diffs"]:
            print("  identical")
    sys.exit(1 if gaps else 0)


if __name__ == "__main__":
    main()
