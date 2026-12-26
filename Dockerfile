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
# hack/lighthouse.sh creates it, as `make docker` does
COPY third_party/lighthouse third_party/lighthouse
ARG VERSION=dev
ARG GIT_COMMIT=unknown
RUN --mount=type=cache,target=/usr/local/cargo/registry \
  --mount=type=cache,target=/usr/local/cargo/git \
  --mount=type=cache,target=/src/target \
  XATU_RELEASE="${VERSION}" XATU_GIT_COMMIT="${GIT_COMMIT}" cargo build --release --locked -p xatu \
  && install -m 0755 target/release/xatu /bin/xatu

FROM debian:bookworm-slim
RUN apt-get update && apt-get -y upgrade && apt-get install -y --no-install-recommends \
  libssl3 \
  ca-certificates \
  && apt-get clean \
  && rm -rf /var/lib/apt/lists/*
COPY --from=builder /bin/xatu /xatu
EXPOSE 5555
ENTRYPOINT ["/xatu"]
