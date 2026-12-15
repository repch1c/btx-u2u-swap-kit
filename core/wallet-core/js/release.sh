#!/usr/bin/env bash
# Make a release folder from a COMMITTED state: the package, the Rust source of exactly that commit,
# the shared test vectors and SHA256SUMS. The package is built from the exported source, not from
# the working tree, so the folder shows that the source gives these bytes.
#   js/release.sh <out-dir> [commit]
# The package comes from the canonical container build (build-container.sh). JS_BUILD may name another
# command that is run in the exported js/ folder and leaves target/pkg, target/btx_swap_core_js.wasm and
# target/TOOLS.txt there, e.g. one that runs build-container.sh on another machine.
set -euo pipefail
OUT=$(mkdir -p "$1" && cd "$1" && pwd)
REV=${2:-HEAD}
cd "$(dirname "$0")/../.."                       # devtree root
SHA=$(git rev-parse --verify "$REV^{commit}")
VER=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' wallet-core/js/pkg/package.json)
NAME="btx-swap-core-js-$VER"
DIR="$OUT/$NAME"
rm -rf "$DIR" && mkdir -p "$DIR"

# 1. source of that commit: the crate, the binding, the vectors it is tested with
git archive --format=tar.gz --prefix="$NAME-src/" -o "$DIR/$NAME-src.tar.gz" "$SHA" \
  wallet-core tests/btxindex/vectors.json tests/lightwallet docs/lightwallet LICENSE

# 2. build from that source in a fresh folder
WORK=$(mktemp -d)
tar -xzf "$DIR/$NAME-src.tar.gz" -C "$WORK"
(cd "$WORK/$NAME-src/wallet-core/js" && ${JS_BUILD:-./build-container.sh} >/dev/null)
IMAGE=$(sed -n 's/^IMAGE=//p' "$WORK/$NAME-src/wallet-core/js/build-container.sh")
PLATFORM=$(sed -n 's/^PLATFORM=//p' "$WORK/$NAME-src/wallet-core/js/build-container.sh")
TOOLS=$(cat "$WORK/$NAME-src/wallet-core/js/target/TOOLS.txt")
mkdir -p "$DIR/package" "$DIR/vectors"
cp "$WORK/$NAME-src/wallet-core/js/target/pkg/"{core.mjs,index.mjs,index.d.ts,package.json} "$DIR/package/"
cp "$WORK/$NAME-src/wallet-core/js/target/btx_swap_core_js.wasm" "$DIR/"
cp "$WORK/$NAME-src/tests/btxindex/vectors.json" "$DIR/vectors/btxindex_vectors.json"
cp "$WORK/$NAME-src/tests/lightwallet/"{p2mr_btxd_vectors.json,rescue_vectors.json,mldsa_guard_vectors.json} "$DIR/vectors/"
rm -rf "$WORK"

# 3. what was used, and the sums
cat > "$DIR/BUILD.txt" <<EOF
$NAME, built from devtree commit $SHA
Canonical build in $IMAGE ($PLATFORM) with
$TOOLS
Rebuild (podman or docker): tar -xzf $NAME-src.tar.gz && $NAME-src/wallet-core/js/build-container.sh
Then compare SHA-256 of wallet-core/js/target/pkg/core.mjs and wallet-core/js/target/btx_swap_core_js.wasm
with SHA256SUMS. A plain build.sh gives the same bytes only on the same host type. The vectors are the shared contract for Rust, Node and Hermes
(wallet-core/js/test/vectors.mjs, diff.mjs, hermes.mjs in the source).
EOF
(cd "$DIR" && find . -type f ! -name SHA256SUMS | sort | xargs shasum -a 256 > SHA256SUMS)
echo "$DIR"
cat "$DIR/SHA256SUMS"
