#!/bin/bash
# Homebrew Rust with rust-src + Zig on Apple Silicon. Native Linux also supported.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $(uname -s) == Linux && $(uname -m) == x86_64 ]]; then
  cargo build --release --locked
  echo target/release/game-relay
else
  export CC_x86_64_unknown_linux_musl="$PWD/deploy/tools/zigcc"
  export AR_x86_64_unknown_linux_musl="$PWD/deploy/tools/zigar"
  export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER="$CC_x86_64_unknown_linux_musl"
  RUSTC_BOOTSTRAP=1 cargo build --locked --release --target x86_64-unknown-linux-musl -Z build-std=std,panic_abort
  file target/x86_64-unknown-linux-musl/release/game-relay
fi
