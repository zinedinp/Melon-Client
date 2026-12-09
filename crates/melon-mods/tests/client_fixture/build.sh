#!/bin/sh
# Builds the client runtime's test module as a Wasm component and as a native library. The tests
# in `src/runtime/tests.rs` skip a build that is missing. Against a local pumpkin-mod, e.g.
#   ./build.sh --config 'patch."https://github.com/zinedinp/pumpkin-mod".pumpkin-mod-client.path="../pumpkin-mod/guest/client"'
set -e
cd "$(dirname "$0")"
cargo build --release --target wasm32-wasip3 "$@"
cargo build --release "$@"
