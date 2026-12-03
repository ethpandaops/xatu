#!/usr/bin/env bash
VARIANT=${3:-all}
source "$(dirname "$0")/lib.sh"
case $VARIANT in
  repeat) KNOBS="repeat=1" ;;
  shared) KNOBS="shared=1" ;;
  selfdup) KNOBS="self_dup=1" ;;
  all) KNOBS="repeat=1&shared=1&self_dup=1" ;;
  *) echo "unknown variant $VARIANT" >&2; exit 2 ;;
esac
start_env
mock_mode "$KNOBS"
start_rm || { echo '{"error":"startup failed"}'; exit 1; }
sleep "${RUN_SECS:-20}"
quiesce
scrape final
mock_stats final
sink_stats final
alive && stop_rm TERM
report --variant "$VARIANT" --shared
