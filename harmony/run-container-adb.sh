#!/bin/sh
set -eu
ROOT=${ALTHDC_DIR:-/data/local/althdc}
LISTEN=${ANCO_ADB_LISTEN:-127.0.0.1:5556}
PORT=${ANCO_ADB_TARGET_PORT:-5555}
# Missing Android is an expected dependency wait, not a daemon crash. Avoid
# consuming hsvc's restart budget while the user is not using Android apps.
trap 'exit 0' TERM INT
echo "Waiting for Android container; this wrapper never changes freezer state" >&2
while :; do
  pid=$(pidof zygote64 2>/dev/null | cut -d ' ' -f 1)
  if [ -n "$pid" ]; then
    exec "$ROOT/bin/anco-adb-relay" "$pid" "$LISTEN" "$PORT"
  fi
  sleep 5
done
