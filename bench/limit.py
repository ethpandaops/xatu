#!/usr/bin/env python3
import argparse
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

from run import HERE, Sampler, sh, wait_ready


def saturated(step, args):
    res = step.get("load_result", {})
    offered, achieved = step["offered"], res.get("throughput_eps") or 0
    reasons = []
    if achieved < args.min_ratio * offered:
        reasons.append(f"achieved {achieved:.0f} < {args.min_ratio:.0%} of offered {offered:.0f}")
    if (res.get("dropped") or res.get("xatu_dropped") or 0) > 0:
        reasons.append("dropped events")
    p99 = (res.get("latency_ms") or {}).get("p99")
    if args.max_p99_ms and p99 and p99 > args.max_p99_ms:
        reasons.append(f"p99 {p99:.0f} ms > {args.max_p99_ms} ms")
    if step.get("exited_early"):
        reasons.append("component exited")
    return reasons


def run_steps(component, impl, binary, rates, args, outdir, steps):
    scenario = HERE / "scenarios" / component
    sh(scenario, "up.sh", timeout=900)
    env = dict(os.environ, BENCH_IMPL=impl)
    try:
        suffix = f"-{rates[0]:g}" if args.restart else ""
        with open(outdir / f"{component}-{impl}-limit{suffix}.log", "w") as log:
            proc = subprocess.Popen([str(binary), component, "--config", "config.yaml"], cwd=scenario,
                                    stdout=log, stderr=subprocess.STDOUT, env=env, start_new_session=True)
            try:
                wait_ready(scenario, proc, args.ready_timeout)
                for rate in rates:
                    sh(scenario, "idle.sh", timeout=120)
                    time.sleep(args.settle)
                    sampler = Sampler(proc.pid)
                    sampler.start()
                    try:
                        out = sh(scenario, "load.sh", args.step, rate, timeout=args.step + 900, capture=True)
                    except subprocess.CalledProcessError as exc:
                        out = f"load.sh failed: {exc}"
                    lines = [line for line in out.splitlines() if line.strip().startswith("{")]
                    step = {
                        "offered": rate,
                        "resources": sampler.stop(),
                        "load_result": json.loads(lines[-1]) if lines else {"raw": out[-2000:]},
                        "exited_early": proc.poll() is not None,
                    }
                    step["saturated"] = saturated(step, args)
                    steps.append(step)
                    print(json.dumps({"component": component, "impl": impl, **step}), flush=True)
                    if done(steps):
                        return
            finally:
                if proc.poll() is None:
                    os.killpg(proc.pid, signal.SIGTERM)
                    try:
                        proc.wait(timeout=30)
                    except subprocess.TimeoutExpired:
                        os.killpg(proc.pid, signal.SIGKILL)
    finally:
        sh(scenario, "down.sh", timeout=300)


def done(steps):
    last = steps[-2:]
    return steps[-1]["exited_early"] or (len(last) == 2 and all(s["saturated"] for s in last))


def limit_one(component, impl, binary, rates, args, outdir):
    steps = []
    if args.restart:
        for rate in rates:
            run_steps(component, impl, binary, [rate], args, outdir, steps)
            if done(steps):
                break
    else:
        run_steps(component, impl, binary, rates, args, outdir, steps)
    sustained = [s for s in steps if not s["saturated"]]
    return {
        "component": component,
        "impl": impl,
        "max_sustained_offered": max((s["offered"] for s in sustained), default=None),
        "max_sustained_achieved": max((s["load_result"].get("throughput_eps") or 0 for s in sustained), default=None),
        "steps": steps,
    }


def main():
    p = argparse.ArgumentParser()
    p.add_argument("component")
    p.add_argument("--rates", required=True, help="comma-separated offered rates, in load.sh's unit")
    p.add_argument("--impls", default="go,rust")
    p.add_argument("--go-bin", default="/tmp/bin/xatu-go")
    p.add_argument("--rust-bin", default=str(HERE.parent / "target/release/xatu"))
    p.add_argument("--step", type=int, default=60)
    p.add_argument("--settle", type=int, default=10)
    p.add_argument("--min-ratio", type=float, default=0.95)
    p.add_argument("--max-p99-ms", type=float, default=0)
    p.add_argument("--ready-timeout", type=int, default=120)
    p.add_argument("--restart", action="store_true",
                   help="start a fresh component for every step, for components whose state grows with load")
    p.add_argument("--out", default=str(HERE / "results" / ("limit-" + time.strftime("%Y%m%dT%H%M%S"))))
    args = p.parse_args()

    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)
    rates = [float(r) for r in args.rates.split(",")]
    bins = {"go": args.go_bin, "rust": args.rust_bin}
    overrides = HERE / "scenarios" / args.component / "bin.json"
    if overrides.exists():
        bins.update(json.loads(overrides.read_text()))
    results = []
    for impl in args.impls.split(","):
        print(f"== limit {args.component} {impl}", file=sys.stderr, flush=True)
        results.append(limit_one(args.component, impl, bins[impl], rates, args, outdir))
        (outdir / "limit.json").write_text(json.dumps(results, indent=2))
    for r in results:
        print(json.dumps({k: r[k] for k in ("component", "impl", "max_sustained_offered", "max_sustained_achieved")}))


if __name__ == "__main__":
    main()
