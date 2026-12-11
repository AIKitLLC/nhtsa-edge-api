# nhtsa-rulite — offline VIN decoder lookups over the NHTSA vPIC
# dataset stored as a rulite (compressed-column) snapshot.
#
# Build (from the repo root, after the rulite/ crate from PR #69
# has landed):
#   docker build -f rulite/Dockerfile -t nhtsa-rulite .
#
# Run:
#   docker run --rm nhtsa-rulite lookup-wmi 1HG --snapshot /data/snapshot
#   docker run --rm nhtsa-rulite models Honda --snapshot /data/snapshot
#   docker run --rm nhtsa-rulite catalog
#
# The published image is ghcr.io/aikitllc/nhtsa-rulite, built and
# pushed by .github/workflows/rulite-release.yml on each release.

FROM rust:1-bookworm AS builder
WORKDIR /src
COPY rulite/Cargo.toml rulite/Cargo.lock rulite/rust-toolchain.toml ./rulite/
COPY rulite/src ./rulite/src
COPY rulite/catalog.json ./rulite/catalog.json
RUN cargo build --release --manifest-path rulite/Cargo.toml \
    && cp rulite/target/release/nhtsa-rulite /usr/local/bin/nhtsa-rulite

FROM debian:bookworm-slim
ARG SNAPSHOT_TARBALL_URL=https://github.com/AIKitLLC/nhtsa-edge-api/releases/download/v0.1.0-rulite/nhtsa-rulite-snapshot-vpiclist-lite-2026-11.tar.gz
RUN apt-get update \
    && apt-get install -y --no-install-recommends curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /usr/local/bin/nhtsa-rulite /usr/local/bin/nhtsa-rulite
COPY rulite/catalog.json /usr/local/share/nhtsa-rulite/catalog.json
# The snapshot is a release artifact (never committed); unpack the
# live snapshot files into /data/snapshot at image build time.
RUN mkdir -p /data/snapshot \
    && curl -fsSL "$SNAPSHOT_TARBALL_URL" | tar -xz -C /data/snapshot
WORKDIR /usr/local/share/nhtsa-rulite
ENTRYPOINT ["nhtsa-rulite"]
CMD ["catalog"]
