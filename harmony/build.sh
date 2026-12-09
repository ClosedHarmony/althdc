#!/bin/sh
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
OHOS_NATIVE=${OHOS_NATIVE:-/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/native}
export ALTDB_HARMONY_SYSROOT="$OHOS_NATIVE/sysroot"
export ALTDB_HARMONY_LLVM="$OHOS_NATIVE/llvm"
export PATH="$OHOS_NATIVE/build-tools/cmake/bin:$PATH"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_OHOS_LINKER="$ALTDB_HARMONY_LLVM/bin/clang"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_OHOS_RUSTFLAGS="-C link-arg=--target=aarch64-linux-ohos -C link-arg=--sysroot=$ALTDB_HARMONY_SYSROOT -C link-arg=-fuse-ld=lld"
cd "$ROOT"
rustup target add aarch64-unknown-linux-ohos
python3 scripts/fetch-deps.py
cargo build --locked --release --target aarch64-unknown-linux-ohos --bin altdb
