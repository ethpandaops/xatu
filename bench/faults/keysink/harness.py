"""Process, metrics and keysink helpers shared by the fault scripts that use keysink."""

import json
import os
import signal
import socket
import subprocess
import threading
import time
import urllib.request

BIN = "/tmp/bin"


def http(method, url, timeout=10):
    req = urllib.request.Request(url, method=method)
    with urllib.request.urlopen(req, timeout=timeout) as rsp:
        return rsp.read()


def get_json(url, timeout=10):
    return json.loads(http("GET", url, timeout))


def wait_for(check, timeout, interval=0.2):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            if check():
                return True
        except Exception:
            pass
        time.sleep(interval)
    return False


def port_open(addr):
    host, port = addr.rsplit(":", 1)
    try:
        socket.create_connection((host, int(port)), timeout=1).close()
        return True
    except OSError:
        return False


def build(repo, pkg, out):
    bench = "./rust/bench/"
    if pkg.startswith(bench):
        repo, pkg = os.path.join(repo, "rust", "bench"), "./" + pkg[len(bench):]
    subprocess.run(["go", "build", "-o", out, pkg], cwd=repo, check=True)


class Proc:
    def __init__(self, args, log, env=None, cwd=None):
        self.log_path = log
        self.log = open(log, "w")
        self.p = subprocess.Popen(args, stdout=self.log, stderr=subprocess.STDOUT, env=env, cwd=cwd,
                                  start_new_session=True)

    def alive(self):
        return self.p.poll() is None

    def signal(self, sig):
        if self.alive():
            os.kill(self.p.pid, sig)

    def wait(self, timeout):
        try:
            return self.p.wait(timeout)
        except subprocess.TimeoutExpired:
            return None

    def stop(self, timeout=10):
        if self.alive():
            self.signal(signal.SIGTERM)
            if self.wait(timeout) is None:
                self.signal(signal.SIGKILL)
                self.wait(5)
        self.log.close()
        return self.p.returncode

    def kill(self):
        self.signal(signal.SIGKILL)
        self.wait(5)
        self.log.close()
        return self.p.returncode


def terminate(proc, grace):
    """Sends SIGTERM and waits up to `grace` seconds, like a Kubernetes pod deletion.
    Returns (exit code or None when it had to be SIGKILLed, seconds until exit)."""
    start = time.time()
    proc.signal(signal.SIGTERM)
    code = proc.wait(grace)
    took = time.time() - start
    if code is None:
        proc.kill()
    else:
        proc.log.close()
    return code, round(took, 2)


def metrics(url):
    """Returns {name{labels}: value} for every sample of a Prometheus text endpoint."""
    out = {}
    try:
        text = http("GET", url, 5).decode()
    except Exception:
        return out
    for line in text.splitlines():
        if not line or line.startswith("#"):
            continue
        key, _, value = line.rpartition(" ")
        try:
            out[key] = float(value)
        except ValueError:
            pass
    return out


def metric_sum(samples, prefix, contains=""):
    return int(sum(v for k, v in samples.items() if k.startswith(prefix) and contains in k))


class KeySink:
    def __init__(self, run_dir, addr, control, keys):
        self.control = f"http://{control}"
        self.proc = Proc([f"{BIN}/keysink", "-addr", addr, "-control", control, "-key", keys],
                         os.path.join(run_dir, "keysink.log"))
        if not wait_for(lambda: self.stats() is not None, 10):
            raise RuntimeError("keysink did not start")

    def stats(self):
        return get_json(f"{self.control}/stats")

    def mode(self, m, **kw):
        q = "&".join([f"m={m}"] + [f"{k}={v}" for k, v in kw.items()])
        http("POST", f"{self.control}/mode?{q}")

    def keys(self):
        out = {}
        for line in http("GET", f"{self.control}/keys", 60).decode().splitlines():
            if line:
                k, n = line.split("\t")
                out[k] = int(n)
        return out

    def settle(self, quiet=3, timeout=90):
        """Waits until the sink has seen no new lines for `quiet` seconds."""
        last, since, deadline = -1, time.time(), time.time() + timeout
        while time.time() < deadline:
            n = self.stats()["lines"]
            if n != last:
                last, since = n, time.time()
            elif time.time() - since >= quiet:
                return n
            time.sleep(0.5)
        return last

    def stop(self):
        self.proc.stop()


class Sampler(threading.Thread):
    """Polls a metrics endpoint until stopped, keeping the last samples it read."""

    def __init__(self, url):
        super().__init__(daemon=True)
        self.url = url
        self.last = {}
        self.running = True

    def run(self):
        while self.running:
            m = metrics(self.url)
            if m:
                self.last = m
            time.sleep(0.1)
