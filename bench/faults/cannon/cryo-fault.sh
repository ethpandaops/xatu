#!/usr/bin/env bash
case $(cat "$FAULT_CRYO_MODE_FILE" 2>/dev/null) in
  fail)
    echo "injected cryo failure" >&2
    exit 1
    ;;
  empty) exit 0 ;;
  *) exec "${FAULT_CRYO_REAL:-/tmp/bin/cryo}" "$@" ;;
esac
