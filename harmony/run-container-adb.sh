#!/bin/sh
set -eu
ROOT=${ALTHDC_DIR:-/data/local/althdc}
LISTEN=${ANCO_ADB_LISTEN:-127.0.0.1:5556}
PORT=${ANCO_ADB_TARGET_PORT:-5555}
attempts=0
while [ "$attempts" -lt 60 ]; do
  pid=$(pidof zygote64 2>/dev/null | cut -d ' ' -f 1)
  if [ -n "$pid" ]; then
    exec "$ROOT/bin/anco-adb-relay" "$pid" "$LISTEN" "$PORT"
  fi
  sleep 5
  attempts=$((attempts + 1))
done
echo "Android container zygote64 unavailable after 300 seconds" >&2
exit 1
