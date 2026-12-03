#!/usr/bin/env python3
import argparse
import json
import os
import signal
import statistics
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
CLK_TCK = os.sysconf("SC_CLK_TCK")
PAGE = os.sysconf("SC_PAGE_SIZE")


def proc_tree(pid):
    parents = {}
    for entry in Path("/proc").iterdir():
        if entry.name.isdigit():
            try:
                parents[int(entry.name)] = int((entry / "stat").read_text().rsplit(")", 1)[1].split()[1])
            except (OSError, IndexError, ValueError):
                pass
    tree, frontier = [pid], [pid]
    while frontier:
        frontier = [c for c, ppid in parents.items() if ppid in frontier]
        tree.extend(frontier)
    return tree


def cpu_ticks(pids):
    total = 0
    for p in pids:
        try:
            fields = Path(f"/proc/{p}/stat").read_text().rsplit(")", 1)[1].split()
            total += int(fields[11]) + int(fields[12])
        except (OSError, IndexError):
            pass
    return total


def rss_bytes(pids):
    total = 0
    for p in pids:
        try:
            total += int(Path(f"/proc/{p}/statm").read_text().split()[1]) * PAGE
        except (OSError, IndexError):
            pass
    return total


def threads(pid):
    try:
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("Threads:"):
                return int(line.split()[1])
    except OSError:
        pass
    return 0


class Sampler(threading.Thread):
    def __init__(self, pid, interval=1.0):
        super().__init__(daemon=True)
        self.pid = pid
        self.interval = interval
        self.samples = []
        self.stop_event = threading.Event()

    def run(self):
        pids = proc_tree(self.pid)
        prev_t, prev_c = time.monotonic(), cpu_ticks(pids)
        while not self.stop_event.wait(self.interval):
            pids = proc_tree(self.pid)
            now, ticks = time.monotonic(), cpu_ticks(pids)
            cpu = (ticks - prev_c) / CLK_TCK / (now - prev_t) * 100
            self.samples.append({"cpu_pct": cpu, "rss_mb": rss_bytes(pids) / 2**20, "threads": threads(self.pid)})
            prev_t, prev_c = now, ticks

    def stop(self):
        self.stop_event.set()
        self.join()
        return summarise(self.samples)


def summarise(samples):
    if not samples:
        return {}
    cpu = [s["cpu_pct"] for s in samples]
    rss = [s["rss_mb"] for s in samples]
    return {
        "samples": len(samples),
        "cpu_pct_avg": round(statistics.fmean(cpu), 2),
        "cpu_pct_p95": round(sorted(cpu)[int(0.95 * (len(cpu) - 1))], 2),
        "rss_mb_avg": round(statistics.fmean(rss), 1),
        "rss_mb_max": round(max(rss), 1),
        "threads_max": max(s["threads"] for s in samples),
    }


def sh(scenario, script, *args, timeout=None, capture=False):
    path = scenario / script
    if not path.exists():
        return ""
    res = subprocess.run(
        ["bash", str(path), *map(str, args)],
        cwd=scenario,
        timeout=timeout,
        check=True,
        stdout=subprocess.PIPE if capture else None,
        text=True,
    )
    return res.stdout if capture else ""


def wait_ready(scenario, proc, timeout):
    start = time.monotonic()
    while time.monotonic() - start < timeout:
        if proc.poll() is not None:
            raise RuntimeError(f"component exited with {proc.returncode} before becoming ready")
        if subprocess.run(["bash", "ready.sh"], cwd=scenario, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL).returncode == 0:
            return time.monotonic()
        time.sleep(0.05)
    raise RuntimeError("component did not become ready in time")


def run_one(component, impl, binary, args, outdir, rep):
    scenario = HERE / "scenarios" / component
    log_path = outdir / f"{component}-{impl}-run{rep}.log"
    result = {"component": component, "impl": impl, "binary": str(binary)}
    sh(scenario, "up.sh", timeout=900)
    env = dict(os.environ, BENCH_IMPL=impl)
    try:
        with open(log_path, "w") as log:
            t0 = time.monotonic()
            proc = subprocess.Popen([str(binary), component, "--config", "config.yaml"], cwd=scenario,
                                    stdout=log, stderr=subprocess.STDOUT, env=env, start_new_session=True)
            try:
                result["startup_s"] = round(wait_ready(scenario, proc, args.ready_timeout) - t0, 3)

                sh(scenario, "idle.sh", timeout=120)
                time.sleep(args.settle)
                sampler = Sampler(proc.pid)
                sampler.start()
                time.sleep(args.idle)
                result["idle"] = sampler.stop()

                sampler = Sampler(proc.pid)
                sampler.start()
                out = sh(scenario, "load.sh", args.load, timeout=args.load + 900, capture=True)
                result["load"] = sampler.stop()
                lines = [line for line in out.splitlines() if line.strip().startswith("{")]
                result["load_result"] = json.loads(lines[-1]) if lines else {"raw": out[-2000:]}
                result["exited_early"] = proc.poll() is not None
            finally:
                t_stop = time.monotonic()
                if proc.poll() is None:
                    os.killpg(proc.pid, signal.SIGTERM)
                    try:
                        proc.wait(timeout=30)
                    except subprocess.TimeoutExpired:
                        os.killpg(proc.pid, signal.SIGKILL)
                        proc.wait()
                result["shutdown_s"] = round(time.monotonic() - t_stop, 3)
    except (RuntimeError, OSError, subprocess.SubprocessError, json.JSONDecodeError) as exc:
        result["error"] = str(exc)
    finally:
        sh(scenario, "down.sh", timeout=300)
    return result


def main():
    p = argparse.ArgumentParser()
    p.add_argument("components", nargs="+")
    p.add_argument("--impls", default="go,rust")
    p.add_argument("--go-bin", default="/tmp/bin/xatu-go")
    p.add_argument("--rust-bin", default=str(HERE.parent / "target/release/xatu"))
    p.add_argument("--idle", type=int, default=60)
    p.add_argument("--load", type=int, default=60)
    p.add_argument("--settle", type=int, default=10)
    p.add_argument("--repeat", type=int, default=1)
    p.add_argument("--ready-timeout", type=int, default=120)
    p.add_argument("--out", default=str(HERE / "results" / time.strftime("%Y%m%dT%H%M%S")))
    args = p.parse_args()

    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)
    bins = {"go": args.go_bin, "rust": args.rust_bin}
    results = []
    for component in args.components:
        overrides = HERE / "scenarios" / component / "bin.json"
        comp_bins = dict(bins, **json.loads(overrides.read_text())) if overrides.exists() else bins
        for rep in range(args.repeat):
            for impl in args.impls.split(","):
                print(f"== {component} {impl} run {rep + 1}", file=sys.stderr, flush=True)
                r = run_one(component, impl, comp_bins[impl], args, outdir, rep + 1)
                r["run"] = rep + 1
                results.append(r)
                print(json.dumps(r), flush=True)
                (outdir / "results.json").write_text(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
