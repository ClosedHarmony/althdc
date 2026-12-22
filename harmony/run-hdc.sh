#!/bin/sh
set -eu
ROOT=${ALTHDC_DIR:-/data/local/althdc}
PORT=${ALTHDC_HDC_PORT:-9711}
KEY=${ALTHDC_HDC_KEY:-$ROOT/hdc/authorized.pub}
ROOT_MODE=${ALTHDC_HDC_ROOT:-false}
case "$PORT" in ''|*[!0-9]*) echo "invalid HDC port" >&2; exit 1 ;; esac
[ -r "$KEY" ] || { echo "missing pre-authorized HDC public key: $KEY" >&2; exit 1; }
case "$ROOT_MODE" in
  true|1|yes) ROOT_ARG=--root ;;
  false|0|no|'') ROOT_ARG= ;;
  *) echo "invalid ALTHDC_HDC_ROOT" >&2; exit 1 ;;
esac

# Foreground service wrapper; let the supervisor apply bounded restart backoff.
attempts=0
while [ "$attempts" -lt 60 ]; do
  address=$(ip -4 -o addr show dev wt0 2>/dev/null | sed -n 's/.* inet \([0-9.]*\)\/.*/\1/p' | head -n 1)
  if [ -n "$address" ]; then
    exec "$ROOT/bin/althdc-hdc" "$address:$PORT" "$KEY" $ROOT_ARG
  fi
  sleep 5
  attempts=$((attempts + 1))
done
echo "NetBird wt0 not ready after 300 seconds" >&2
exit 1
