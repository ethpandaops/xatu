#!/usr/bin/env bash
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

curl -fs "$METRICS_URL" > /dev/null || exit 1
exec 3<>"/dev/tcp/${INPUT_ADDR%:*}/${INPUT_ADDR#*:}" || exit 1
exec 3>&-
