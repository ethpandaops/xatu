import gzip
import json
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

data_port, control_port = int(sys.argv[1]), int(sys.argv[2])
lock = threading.Lock()
seen = {}
events = 0
rejected = 0
delay = [0.0]


def identity(e):
    name = e["event"]["name"]
    data = next(v for k, v in e.items() if k not in ("event", "meta"))
    client = e["meta"]["client"]
    extra = next(v for v in client.values() if isinstance(v, dict) and "relay" in v)
    return name, extra["relay"]["name"], str(data.get("slot", "")), data.get("block_hash", "")


class Data(BaseHTTPRequestHandler):
    def do_POST(self):
        global events, rejected
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if self.headers.get("Content-Encoding") == "gzip":
            body = gzip.decompress(body)
        if delay[0] > 0:
            time.sleep(delay[0])
        now = int(time.time() * 1000)
        keys = []
        try:
            for line in body.splitlines():
                if line.strip():
                    keys.append(identity(json.loads(line)))
        except Exception:
            with lock:
                rejected += 1
            self.send_response(400)
            self.end_headers()
            return
        with lock:
            for k in keys:
                count, first = seen.get(k, (0, now))
                seen[k] = (count + 1, first)
            events += len(keys)
        self.send_response(200)
        self.end_headers()

    def log_message(self, *a):
        pass


class Control(BaseHTTPRequestHandler):
    def reply(self, body, ctype="application/json"):
        self.send_response(200)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        with lock:
            if self.path.startswith("/stats"):
                unique = len(seen)
                by_name = {}
                for (n, _, _, _), (c, _) in seen.items():
                    e = by_name.setdefault(n, {"events": 0, "unique": 0})
                    e["events"] += c
                    e["unique"] += 1
                body = json.dumps({"events": events, "unique": unique, "duplicates": events - unique, "rejected": rejected, "by_name": by_name}).encode()
                return self.reply(body)
            if self.path.startswith("/dump"):
                lines = [f"{n}\t{r}\t{s}\t{h}\t{c}\t{f}" for (n, r, s, h), (c, f) in seen.items()]
                return self.reply(("\n".join(lines) + "\n").encode(), "text/plain")
        self.send_response(404)
        self.end_headers()

    def do_POST(self):
        global events, rejected
        if self.path.startswith("/reset"):
            with lock:
                seen.clear()
                events = rejected = 0
        if self.path.startswith("/mode"):
            body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
            delay[0] = json.loads(body or b"{}").get("delay_ms", 0) / 1000
        self.reply(b"{}")

    def log_message(self, *a):
        pass


threading.Thread(target=ThreadingHTTPServer(("127.0.0.1", control_port), Control).serve_forever, daemon=True).start()
ThreadingHTTPServer(("127.0.0.1", data_port), Data).serve_forever()
