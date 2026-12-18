#!/usr/bin/env bash
# Build the Rust static library and generate the Swift bindings into build/gen.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
mkdir -p build/gen
cargo build --release -p lobbit-ffi
cargo run --release -p lobbit-ffi --bin uniffi-bindgen -- \
  generate --library target/release/liblobbit_ffi.dylib --language swift --out-dir build/gen
