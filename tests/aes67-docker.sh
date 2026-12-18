#!/usr/bin/env bash
# Build with network access, then exercise the real bridge on loopback only.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cache="${XDG_CACHE_HOME:-$HOME/.cache}/spin2dante-aes67"
mkdir -p "$cache"/{cargo,target}
cp -r Cargo.toml src tests addons vendor "$tmp/"
image=$(docker build -q - <<'DOCKER'
FROM rust:1-alpine
RUN apk add --no-cache musl-dev pkgconfig alsa-lib-dev bash git jq
DOCKER
)
options=(
    --rm --user "$(id -u):$(id -g)" --workdir /build
    -v "$tmp:/build" -v "$cache/cargo:/cargo" -v "$cache/target:/target"
    -e HOME=/tmp -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target
    -e CARGO_PROFILE_DEV_DEBUG=0 -e RUSTFLAGS="-C target-feature=-crt-static"
)
# Supply a checkout for a locally pinned commit. Copy Git objects only,
# leaving the host checkout, its worktree pointers and Git config alone.
if [[ -n "${1:-}" ]]; then
    git clone --quiet --bare --no-local "$1" "$tmp/inferno.git"
    options+=(
        -e CARGO_NET_GIT_FETCH_WITH_CLI=true -e GIT_CONFIG_COUNT=1
        -e GIT_CONFIG_KEY_0=url.file:///build/inferno.git.insteadOf
        -e GIT_CONFIG_VALUE_0=https://github.com/salanki/inferno.git
    )
fi
docker run "${options[@]}" "$image" cargo test --no-run
docker run "${options[@]}" --network none "$image" bash -ec '
    bash tests/addon-aes67.sh
    cargo test --offline
    cargo test --offline --test aes67_loopback -- --ignored
'
