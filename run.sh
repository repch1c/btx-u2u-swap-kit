#!/bin/bash
# Rerun the user-to-user swap demo (regtest). Usage:
#   ./run.sh <dir with btxd> <dir with bitcoind> <btx source tree at that commit> [python]
# Needs: btxd built from btxchain/btx release-0.34.18 (b8f522e3), Bitcoin Core 32.1 bitcoind,
# Rust (cargo), Python 3.11+ with the `cryptography` package. Node is optional (JS tests).
set -u
H=$(cd "$(dirname "$0")" && pwd)
BTXBIN=${1:?btxd dir}; BTCBIN=${2:?bitcoind dir}; BTXTREE=${3:?btx source tree}; PY=${4:-python3}
OUT=$H/out/$(date -u +%Y%m%dT%H%M%SZ); SCR=$(mktemp -d /tmp/u2u.XXXXXX)
mkdir -p "$OUT" "$H/bin"
ln -sf "$BTXBIN/btxd" "$H/bin/btxd"; ln -sf "$BTCBIN/bitcoind" "$H/bin/bitcoind"
{
echo "=== $(date -u +%Y-%m-%dT%H:%M:%SZ)"
echo "btx tree $(git -C "$BTXTREE" rev-parse HEAD 2>/dev/null)"
echo "scratch $SCR (node datadirs and logs)"
shasum -a 256 "$H/bin/btxd" "$H/bin/bitcoind" | sed "s#$H/##"
echo "--- core: cargo test, native runner"
(cd "$H/core/wallet-core" && cargo fetch --locked >/dev/null 2>&1)
(cd "$H/core/wallet-core" && cargo test --offline 2>&1 | grep "^test result" | awk '{p+=$4; f+=$6} END {print "rust tests passed", p, "failed", f}')
(cd "$H/core/wallet-core" && cargo build --offline --release -p btx-swap-core-js --bin call_native 2>&1 | tail -1)
if command -v wasm2js >/dev/null && command -v node >/dev/null; then
  echo "--- core: JS package and JS tests"
  (cd "$H/core/wallet-core/js" && ./build.sh 2>&1 | grep "core.mjs$")
  (cd "$H/core/wallet-core" && node js/test/claim.mjs 5000 1125 | tail -2 && node js/test/vectors.mjs | tail -1)
else
  echo "--- core: JS tests skipped (needs node and binaryen's wasm2js)"
fi
echo "--- demo"
"$PY" -I "$H/demo/u2u_demo.py" --bin "$H/bin" --pylib "$H/pylib" --btx-tree "$BTXTREE" \
  --core-native "$H/core/wallet-core/target/release/call_native" --out "$OUT" --scratch "$SCR"
echo "demo exit $?"
} 2>&1 | tee "$OUT/run.log"
