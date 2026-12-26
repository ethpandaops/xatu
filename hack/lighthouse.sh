#!/usr/bin/env bash
# Checks out the Lighthouse revision Cargo.toml pins into third_party/lighthouse and patches it for
# consensus-specs v1.7.3.
set -euo pipefail
cd "$(dirname "$0")/.."
rev=$(sed -n 's|^types = { git = "https://github.com/sigp/lighthouse", rev = "\([0-9a-f]*\)".*|\1|p' Cargo.toml)
dir=third_party/lighthouse
rm -rf "$dir"
git init -q "$dir"
git -C "$dir" fetch -q --depth 1 https://github.com/sigp/lighthouse "$rev"
git -C "$dir" checkout -q FETCH_HEAD
git -C "$dir" apply "$PWD/third_party/lighthouse-izar-v1.7.3.patch"
rm -rf "$dir/.git"
# cargo-deny takes a crate that can be published for one with wildcard dependencies
find "$dir" -name Cargo.toml -exec sed -i 's/^\[package\]$/&\npublish = false/' {} +
