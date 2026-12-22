#!/bin/sh
set -eu
PORT=${ALTHDC_HDC_PORT:-9711}
case "$PORT" in ''|*[!0-9]*) echo "invalid HDC port" >&2; exit 1 ;; esac

# Configure the system hdcd used by USB HDC. A second HDC protocol server
# cannot reproduce the system debug session required by UI tools.
attempts=0
while [ "$attempts" -lt 60 ]; do
  if ip -4 -o addr show dev wt0 2>/dev/null | grep -q ' inet '; then
    param set persist.hdc.port "$PORT"
    param set persist.hdc.mode tcp
    exec /bin/sh -c 'while :; do sleep 3600; done'
  fi
  sleep 5
  attempts=$((attempts + 1))
done
echo "NetBird wt0 not ready after 300 seconds" >&2
exit 1
