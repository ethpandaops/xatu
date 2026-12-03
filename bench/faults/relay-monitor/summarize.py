import json
import sys
from collections import OrderedDict


def span(values):
    values = [v for v in values if v is not None]
    if not values:
        return "-"
    lo, hi = min(values), max(values)
    return f"{lo}" if lo == hi else f"{lo}–{hi}"


rows = OrderedDict()
for arg in sys.argv[1:]:
    label, _, path = arg.rpartition("=")
    for line in open(path):
        line = line.strip()
        if not line:
            continue
        r = json.loads(line)
        if label and r.get("impl") != "go":
            r["impl"] = f"{r['impl']} {label}"
        if "error" in r:
            key = (r.get("scenario"), r.get("args", ""), r.get("impl"), r.get("relays", ""))
            rows.setdefault(key, []).append(r)
            continue
        rows.setdefault((r["scenario"], r["variant"], r["impl"], r["relays"]), []).append(r)

cols = ["offered", "acked", "delivered", "lost", "duplicated", "dropped", "failed", "exit_code", "shutdown_ms"]
print("| scenario | variant | impl (relays) | runs | " + " | ".join(cols) + " | loss counted |")
print("|" + "---|" * (len(cols) + 5))
for (scenario, variant, impl, relays), rs in rows.items():
    ok = [r for r in rs if "error" not in r]
    cells = [span([r.get(c) for r in ok]) for c in cols]
    counted = sorted({"yes" if r["loss_counted"] else "no" for r in ok}) or ["-"]
    errors = len(rs) - len(ok)
    runs = f"{len(ok)}" + (f" (+{errors} failed)" if errors else "")
    print(f"| {scenario} | {variant} | {impl} ({relays}) | {runs} | " + " | ".join(cells) + f" | {'/'.join(counted)} |")
