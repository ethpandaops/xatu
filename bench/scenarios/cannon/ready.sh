#!/usr/bin/env bash
source "$(dirname "$0")/env.sh"
curl -sf "http://$CANNON_METRICS/metrics" | grep -q '^xatu_cannon_epoch_iterator_finalized_checkpoint_epoch'
