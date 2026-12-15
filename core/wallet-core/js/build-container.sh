#!/usr/bin/env bash
# The CANONICAL build of the JS package: build.sh inside one pinned Linux container, so every machine
# gets the same bytes. A plain build.sh is reproducible only on the same host type, because cargo
# mixes the host triple (rustc -vV) into its crate hashes, which changes symbol hashes and layout.
#
#   js/build-container.sh              # needs podman or docker (ENGINE=... to choose), and network
#
# Pinned: the image by platform digest (rust:1.97.1-slim-bookworm, linux/amd64; on other hosts the
# engine emulates it, e.g. Rosetta or qemu), binaryen 133 by SHA-256, the crates by Cargo.lock.
# Network is used only to fetch these; the build itself runs offline in the container.
# Output: target/pkg/ (core.mjs, index.mjs, index.d.ts, package.json) and target/btx_swap_core_js.wasm.
set -euo pipefail

IMAGE=docker.io/library/rust@sha256:39f68a3e8e3ff425f8945ffa91128e60ff930d53e17fbb5214e95824bdd46f1b
PLATFORM=linux/amd64
BINARYEN=binaryen-version_133-x86_64-linux.tar.gz
BINARYEN_URL=https://github.com/WebAssembly/binaryen/releases/download/version_133/$BINARYEN
BINARYEN_SHA256=2dc9c7813f5375db93d96ead4b78222fcc3e2677bbb832297af4797782a37489

JS=$(cd "$(dirname "$0")" && pwd)
CORE=$(cd "$JS/.." && pwd)
ENGINE=${ENGINE:-$(command -v podman || command -v docker || true)}
[ -n "$ENGINE" ] || { echo "build-container.sh: need podman or docker (or ENGINE=...)" >&2; exit 1; }

sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

CACHE=$JS/target/container
mkdir -p "$CACHE"
if [ ! -f "$CACHE/$BINARYEN" ] || [ "$(sha256 "$CACHE/$BINARYEN")" != "$BINARYEN_SHA256" ]; then
  curl -sSfL -o "$CACHE/$BINARYEN.part" "$BINARYEN_URL"
  mv "$CACHE/$BINARYEN.part" "$CACHE/$BINARYEN"
fi
[ "$(sha256 "$CACHE/$BINARYEN")" = "$BINARYEN_SHA256" ] || { echo "build-container.sh: binaryen checksum mismatch" >&2; exit 1; }

OUT=$JS/target/container/out
rm -rf "$OUT" && mkdir -p "$OUT"

# Inside: fixed paths (/build, /usr/local/cargo, /usr/local/rustup), fixed host x86_64-unknown-linux-gnu.
# The source is copied without any target/ folder, so nothing built outside can leak in.
"$ENGINE" run --rm --platform "$PLATFORM" \
  -v "$CORE":/src:ro -v "$CACHE/$BINARYEN":/binaryen.tar.gz:ro -v "$OUT":/out \
  "$IMAGE" bash -euo pipefail -c '
    tar -xzf /binaryen.tar.gz -C /opt
    export PATH=/opt/binaryen-version_133/bin:$PATH
    mkdir -p /build/wallet-core
    tar -C /src --exclude=./target --exclude=./js/target -cf - . | tar -C /build/wallet-core -xf -
    rustup target add wasm32-unknown-unknown >/dev/null 2>&1
    cd /build/wallet-core && cargo fetch --locked -q
    cd js && ./build.sh
    mkdir -p /out/pkg && cp target/pkg/* /out/pkg/ && cp target/btx_swap_core_js.wasm /out/
    { rustc --version; wasm2js --version; } > /out/TOOLS.txt'

rm -rf "$JS/target/pkg" && mkdir -p "$JS/target/pkg"
cp "$OUT"/pkg/* "$JS/target/pkg/"
cp "$OUT/btx_swap_core_js.wasm" "$JS/target/"
cp "$OUT/TOOLS.txt" "$JS/target/TOOLS.txt"
for f in "$JS/target/btx_swap_core_js.wasm" "$JS/target/pkg/core.mjs"; do echo "$(sha256 "$f")  ${f#"$JS"/}"; done
echo "canonical build: $IMAGE ($PLATFORM), $(tr '\n' ',' < "$JS/target/TOOLS.txt" | sed 's/,$//')"
