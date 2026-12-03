#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-/tmp/bench/sizes}
mkdir -p "$out"

(cd "$root/rust/bench" && CGO_ENABLED=1 go build -ldflags "-s -w" -o "$out/xatu-go" github.com/ethpandaops/xatu)
(cd "$root/rust" && cargo build --release -p xatu --locked)
cp "$root/rust/target/release/xatu" "$out/xatu-rust"

for impl in go rust; do
  ctx=$(mktemp -d)
  cp "$out/xatu-$impl" "$ctx/xatu"
  docker build -q -f "$root/rust/bench/images/Dockerfile" -t "xatu-bench:$impl" "$ctx" >/dev/null
  rm -rf "$ctx"
done

printf '{"binary_bytes":{"go":%d,"rust":%d},"image_bytes":{"go":%d,"rust":%d}}\n' \
  "$(stat -c %s "$out/xatu-go")" "$(stat -c %s "$out/xatu-rust")" \
  "$(docker image inspect xatu-bench:go --format '{{.Size}}')" \
  "$(docker image inspect xatu-bench:rust --format '{{.Size}}')"
