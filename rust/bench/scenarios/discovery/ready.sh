#!/usr/bin/env bash
source "$(dirname "$0")/env.sh"
curl -sf "http://$METRICS_ADDR/metrics" 2>/dev/null | grep -q '^xatu_discovery_discovered_node_records_total'
