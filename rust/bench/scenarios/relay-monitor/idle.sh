#!/usr/bin/env bash
set -euo pipefail
curl -fsS -X POST "http://127.0.0.1:26110/mock/mode?bids=100&load=0" >/dev/null
