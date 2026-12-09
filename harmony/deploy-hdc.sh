#!/bin/sh
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
HDC=${HDC:-hdc}
REMOTE=${REMOTE:-/data/local/althdc}
BINARY=${ALTHDC_BINARY:-$ROOT/target/aarch64-unknown-linux-ohos/release/altdb}

[ -x "$BINARY" ] || {
  echo "missing executable: $BINARY" >&2
  echo "build with sh harmony/build.sh first" >&2
  exit 1
}

"$HDC" shell "mkdir -p '$REMOTE/bin' '$REMOTE/run' '$REMOTE/certs'"
"$HDC" file send "$BINARY" "$REMOTE/bin/althdc.new"
"$HDC" shell "mv '$REMOTE/bin/althdc.new' '$REMOTE/bin/althdc'"
"$HDC" shell "chmod 755 '$REMOTE/bin/althdc'"
echo "installed at $REMOTE/bin/althdc"
echo "run as root: ALTHDC_DIR=$REMOTE $REMOTE/bin/althdc daemon >$REMOTE/run/daemon.log 2>&1 &"
