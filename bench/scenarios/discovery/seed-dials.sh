#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"
COUNT=${1:-5500}
{
  echo "COPY node_record (enr, id, ip4, tcp4, udp4, eth2) FROM STDIN;"
  "$BIN_DIR/discv-net" -print-fake "$COUNT" -ip-prefix 127.79 -seed 3 -beacon "" -control 127.0.0.1:0 |
    awk -F'\t' '{ printf "%s\tv4\t%s\t30303\t30303\t%s\n", $1, $2, ($3 == "" ? "\\N" : "\\\\x" $3) }'
  echo '\.'
} | psql_q
echo "seeded $COUNT unreachable node records on 127.79.0.0/16"
