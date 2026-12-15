#!/usr/bin/env bash
# Build the JS package: Rust -> WebAssembly -> plain JavaScript (wasm2js), no native code.
# Reproducible on the same host type: pinned Rust (rust-toolchain.toml) and binaryen, no local paths
# in the output. The canonical, host-independent build is build-container.sh.
# Needs: rustup with the wasm32-unknown-unknown target, binaryen (wasm-opt, wasm2js). Offline.
set -euo pipefail
cd "$(dirname "$0")"

RUST_WANT=1.97.1
BINARYEN_WANT=133
rustc --version | grep -q "^rustc $RUST_WANT " || { echo "build.sh: need rustc $RUST_WANT" >&2; exit 1; }
wasm2js --version | grep -q "version $BINARYEN_WANT\b" || { echo "build.sh: need binaryen $BINARYEN_WANT" >&2; exit 1; }

# Panic and debug strings carry source paths. Map every machine-specific prefix to a fixed one,
# so the same source gives the same bytes on any machine (and no user name leaks into the file).
CORE="$(cd .. && pwd)"
REGISTRY="${CARGO_HOME:-$HOME/.cargo}/registry/src"
SYSROOT="$(rustc --print sysroot)"
export RUSTFLAGS="--remap-path-prefix=$CORE=/btx-swap-core --remap-path-prefix=$REGISTRY=/cargo --remap-path-prefix=$SYSROOT=/rust"
export CARGO_TARGET_DIR=target/release-js   # its own dir: other RUSTFLAGS must not reuse it

cargo build --offline --locked --profile js -p btx-swap-core-js --target wasm32-unknown-unknown --lib
W=$CARGO_TARGET_DIR/wasm32-unknown-unknown/js/btx_swap_core_js.wasm

# The module must import nothing (sans-IO): no clock, no random, no host calls.
if wasm-dis "$W" | grep -q '^ (import'; then
  echo "build.sh: the module imports something; refusing" >&2
  exit 1
fi
# No machine paths may be left.
if strings "$W" | grep -qE "$HOME|/Users/|/home/"; then
  echo "build.sh: a local path is left in the module; refusing" >&2
  exit 1
fi

# Features rustc enables by default; lower the ones wasm2js cannot express, then translate.
F=(--enable-mutable-globals --enable-nontrapping-float-to-int --enable-bulk-memory
   --enable-bulk-memory-opt --enable-sign-ext --enable-reference-types --enable-multivalue
   --enable-call-indirect-overlong)
wasm-opt "$W" "${F[@]}" --llvm-memory-copy-fill-lowering --llvm-nontrapping-fptoint-lowering \
  -Os -o target/lowered.wasm
# The whole package goes to target/pkg (build output; pkg/ holds only the hand-written files).
mkdir -p target/pkg
wasm2js target/lowered.wasm "${F[@]}" -O2 -o target/pkg/core.mjs
cp pkg/index.mjs pkg/index.d.ts pkg/package.json target/pkg/

cp "$W" target/btx_swap_core_js.wasm
if command -v sha256sum >/dev/null; then sha256sum target/btx_swap_core_js.wasm target/pkg/core.mjs
else shasum -a 256 target/btx_swap_core_js.wasm target/pkg/core.mjs; fi
echo "built target/pkg/core.mjs ($(wc -c < target/pkg/core.mjs | tr -d ' ') bytes) with $(rustc --version), $(wasm2js --version)"
