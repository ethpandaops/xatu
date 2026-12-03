#!/usr/bin/env bash
set -euo pipefail
curl -fsS -o /dev/null http://127.0.0.1:26140/metrics
stats=$(curl -fsS http://127.0.0.1:26110/mock/stats)
python3 -c 'import json,sys; s=json.loads(sys.argv[1]); sys.exit(0 if s.get("beacon_genesis_requests",0)>0 and s.get("beacon_spec_requests",0)>0 else 1)' "$stats"
