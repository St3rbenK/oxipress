# syntax=docker/dockerfile:1
# Multi-stage production container for Oxipress (`oxipress`).
# Works directly with:
#   - Vercel Container Runtime (auto-detected via root Dockerfile + vercel.json)
#   - Cloudflare Containers (deploy/cloudflare/wrangler.jsonc)
#   - Fly.io, Railway, Render, and standard Docker (`docker build -t oxipress .`)
#
# Fast path: when `BUILD_FROM_SOURCE=0` (default) and the matching GitHub
# Release tarball is publicly downloadable, installs the prebuilt `oxipress`
# binary in seconds; otherwise falls back automatically to compiling from
# source with BuildKit cargo caches (`--build-arg BUILD_FROM_SOURCE=1` forces
# a source build for custom Rust plugins/themes).

FROM rust:1-bookworm AS builder

ARG TARGETARCH
ARG OXIPRESS_PREBUILT_VERSION=1.0.0
ARG BUILD_FROM_SOURCE=0
ARG OXIPRESS_FEATURES=""

WORKDIR /src

# Copy workspace manifests and source.
COPY Cargo.toml Cargo.lock LICENSE NOTICE ./
COPY crates ./crates
COPY wp-content ./wp-content
COPY assets ./assets
COPY deploy/entrypoint.sh ./deploy/entrypoint.sh

ENV CARGO_INCREMENTAL=0 \
    CARGO_PROFILE_RELEASE_LTO=false \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    set -eu; \
    case "${TARGETARCH:-$(uname -m)}" in \
      amd64|x86_64) rel_arch="x86_64" ;; \
      arm64|aarch64) rel_arch="aarch64" ;; \
      *) rel_arch="" ;; \
    esac; \
    mkdir -p /srv/bin /srv/stage/wp-content; \
    used_prebuilt=0; \
    if [ "${BUILD_FROM_SOURCE}" != "1" ] && [ -n "${OXIPRESS_PREBUILT_VERSION}" ] && [ -n "${rel_arch}" ]; then \
      url="https://github.com/St3rbenK/oxipress/releases/download/v${OXIPRESS_PREBUILT_VERSION}/oxipress-${OXIPRESS_PREBUILT_VERSION}-linux-${rel_arch}.tar.gz"; \
      if curl -fsSL --retry 2 --max-time 60 "${url}" -o /tmp/oxipress-prebuilt.tar.gz 2>/dev/null; then \
        mkdir -p /tmp/oxipress-prebuilt \
        && tar -xzf /tmp/oxipress-prebuilt.tar.gz --strip-components=1 -C /tmp/oxipress-prebuilt \
        && cp /tmp/oxipress-prebuilt/bin/oxipress /srv/bin/oxipress \
        && chmod 0755 /srv/bin/oxipress \
        && rm -rf /tmp/oxipress-prebuilt /tmp/oxipress-prebuilt.tar.gz \
        && used_prebuilt=1; \
      fi; \
    fi; \
    if [ "${used_prebuilt}" != "1" ]; then \
      if [ -n "${OXIPRESS_FEATURES}" ]; then \
        cargo build --release --no-default-features --features "${OXIPRESS_FEATURES}" --locked -p oxipress --bin oxipress; \
      else \
        cargo build --release --locked -p oxipress --bin oxipress; \
      fi; \
      cp /src/target/release/oxipress /srv/bin/oxipress; \
      strip /srv/bin/oxipress; \
    fi; \
    cp -R /src/assets/. /srv/stage/; \
    cp -R /src/wp-content/. /srv/stage/wp-content/; \
    find /srv/stage/wp-content \( -name 'Cargo.toml' -o -name 'Cargo.lock' -o -name '*.rs' \) -delete; \
    find /srv/stage/wp-content -type d \( -name 'src' -o -name 'target' -o -name 'tests' -o -name 'uploads' -o -name 'cache' -o -name 'languages' -o -name 'database' \) -prune -exec rm -rf {} +

FROM ubuntu:24.04 AS runtime

ARG TARGETARCH
ARG LITESTREAM_VERSION=0.5.19
ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && case "${TARGETARCH:-$(uname -m)}" in \
         amd64|x86_64) ls_arch="x86_64" ;; \
         arm64|aarch64) ls_arch="arm64" ;; \
         *) echo "Unsupported arch: ${TARGETARCH:-$(uname -m)}" >&2; exit 1 ;; \
       esac \
    && curl -fsSL "https://github.com/benbjohnson/litestream/releases/download/v${LITESTREAM_VERSION}/litestream-${LITESTREAM_VERSION}-linux-${ls_arch}.tar.gz" \
       | tar -xz -C /usr/local/bin litestream \
    && chmod 0755 /usr/local/bin/litestream \
    && groupadd --system --gid 1001 oxipress \
    && useradd --system --uid 1001 --gid oxipress --home-dir /srv/oxipress --shell /usr/sbin/nologin oxipress

WORKDIR /srv/oxipress

COPY --from=builder /srv/bin/oxipress /usr/local/bin/oxipress
COPY --from=builder /src/deploy/entrypoint.sh /usr/local/bin/oxipress-entrypoint.sh
COPY --from=builder /src/LICENSE /srv/oxipress/LICENSE
COPY --from=builder /src/NOTICE /srv/oxipress/NOTICE
COPY --from=builder /srv/stage/ /srv/oxipress/

RUN chmod 0755 /usr/local/bin/oxipress /usr/local/bin/oxipress-entrypoint.sh \
    && mkdir -p /srv/oxipress/wp-content/uploads \
             /srv/oxipress/wp-content/database \
             /srv/oxipress/wp-content/languages \
             /srv/oxipress/wp-content/cache \
             /var/log/oxipress \
    && chown -R oxipress:oxipress /srv/oxipress/wp-content/uploads \
                          /srv/oxipress/wp-content/database \
                          /srv/oxipress/wp-content/languages \
                          /srv/oxipress/wp-content/cache \
                          /var/log/oxipress

USER oxipress

EXPOSE 8080

HEALTHCHECK --interval=15s --timeout=3s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:${PORT:-8080}/__oxipress/health >/dev/null || exit 1

ENTRYPOINT ["/usr/local/bin/oxipress-entrypoint.sh"]
CMD []
