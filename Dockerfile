FROM rust:1.100-bookworm AS builder
RUN apt-get update && apt-get install -y --no-install-recommends \
  cmake \
  protobuf-compiler \
  libprotobuf-dev \
  libssl-dev \
  libzstd-dev \
  zlib1g-dev \
  && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY pkg/proto pkg/proto
COPY deploy/migrations/clickhouse deploy/migrations/clickhouse
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates crates
ARG VERSION=dev
ARG GIT_COMMIT=unknown
RUN --mount=type=cache,target=/usr/local/cargo/registry \
  --mount=type=cache,target=/usr/local/cargo/git \
  --mount=type=cache,target=/src/target \
  XATU_RELEASE="${VERSION}" XATU_GIT_COMMIT="${GIT_COMMIT}" cargo build --release --locked -p xatu \
  && install -m 0755 target/release/xatu /bin/xatu

# cryo is the execution-layer extractor used by EL cannon. We build from git
# (matching ethpandaops/base-images clickhouse-tools, the source of the legacy
# pipeline's data): master's `blocks` dataset exposes gas_limit, which the
# 0.3.2 crates.io release omits. cryo's column output is the schema contract for
# the canonical_execution_* routes, and the state-read datasets' semantics vary
# across cryo versions, so we PIN to a specific commit for reproducible builds
# and stable data. This ARG line is the single place the cryo ref is pinned:
# every build path (docker build, docker compose, `make docker`, and the
# release cryo image) builds this Dockerfile, so bump it here to upgrade cryo
# everywhere. Override with --build-arg CRYO_GIT_REF=<ref> for ad-hoc testing.
# Rust is pinned because the cryo ref is: cryo's lockfile carries ethnum
# 1.5.0, whose IntErrorKind transmute fails to compile (E0512) from rustc
# 1.97.0. The floating rust:1 tag only bit when a new stable invalidated the
# cryo-buildcache layer. Unpin (or bump) together with CRYO_GIT_REF once
# cryo's lockfile moves to an ethnum that builds on current stable.
# The lockfile's alloy-eip7702 0.4.1 decodes an authorization chain_id as u64 and
# fails the whole block on a larger one; the patch saturates it (cryo never outputs it).
# cryo's `blocks` dataset has no blob gas columns; the second patch adds
# blob_gas_used and excess_blob_gas.
# cryo's `transactions` dataset decodes blocks and receipts with alloy's Ethereum
# envelope and fails a whole block on a transaction type it does not know, such as
# an EIP-8141 frame transaction; the third patch decodes those with AnyNetwork.
FROM rust:1.96-bookworm AS cryo-builder
ARG CRYO_GIT_REF=559b65455d7ef6b03e8e9e96a0e50fd4fe8a9c86
COPY deploy/cryo/alloy-eip7702-uint256-auth-chain-id.patch /tmp/alloy-eip7702.patch
COPY deploy/cryo/cryo-blocks-blob-gas.patch /tmp/cryo-blocks-blob-gas.patch
COPY deploy/cryo/cryo-transactions-any-tx-type.patch /tmp/cryo-transactions-any-tx-type.patch
RUN git clone --quiet https://github.com/paradigmxyz/cryo /src/cryo \
  && git -C /src/cryo checkout --quiet "${CRYO_GIT_REF}" \
  && cd /src/cryo \
  && git apply /tmp/cryo-blocks-blob-gas.patch \
  && git apply /tmp/cryo-transactions-any-tx-type.patch \
  && cargo fetch --locked \
  && cp -R "${CARGO_HOME}"/registry/src/*/alloy-eip7702-0.4.1 alloy-eip7702 \
  && git apply --directory=alloy-eip7702 /tmp/alloy-eip7702.patch \
  && printf '\n[patch.crates-io]\nalloy-eip7702 = { path = "alloy-eip7702" }\n' >> Cargo.toml \
  && sed -i '/^name = "alloy-eip7702"$/,/^$/{/^source = /d;/^checksum = /d}' Cargo.lock \
  && cargo build --release --locked -p cryo_cli \
  && install -m 0755 target/release/cryo /usr/local/cargo/bin/cryo \
  && rm -rf /src/cryo

FROM scratch AS cryo-bin
COPY --from=cryo-builder /usr/local/cargo/bin/cryo /cryo

FROM debian:bookworm-slim
RUN apt-get update && apt-get -y upgrade && apt-get install -y --no-install-recommends \
  libssl3 \
  ca-certificates \
  && apt-get clean \
  && rm -rf /var/lib/apt/lists/*
COPY --from=builder /bin/xatu /xatu
COPY --from=cryo-builder /usr/local/cargo/bin/cryo /usr/local/bin/cryo
EXPOSE 5555
ENTRYPOINT ["/xatu"]
