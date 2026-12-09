FROM debian:bookworm-slim AS libs
RUN mkdir -p /out \
  && cp -L /usr/lib/*-linux-gnu/libz.so.1 /usr/lib/*-linux-gnu/libzstd.so.1 /out/

FROM gcr.io/distroless/cc-debian12:latest AS distroless
COPY --from=libs /out/ /usr/local/lib/
ENV LD_LIBRARY_PATH=/usr/local/lib
COPY xatu /xatu
ENTRYPOINT ["/xatu"]

FROM debian:bookworm-slim AS debian-base
RUN apt-get update && apt-get -y upgrade && apt-get install -y --no-install-recommends \
  libssl3 \
  ca-certificates \
  && apt-get clean \
  && rm -rf /var/lib/apt/lists/*
COPY xatu /xatu
ENTRYPOINT ["/xatu"]

FROM debian-base AS debian

FROM debian-base AS cryo
COPY cryo /usr/local/bin/cryo
EXPOSE 5555
