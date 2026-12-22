#!/bin/sh
set -eu
PORT=${ALTHDC_HDC_PORT:-9711}
ALLOWED=${ALTHDC_HDC_ALLOWED:-wt0}
case "$PORT" in ''|*[!0-9]*) echo "invalid HDC port" >&2; exit 1 ;; esac

# Configure the system hdcd used by USB HDC. A second HDC protocol server
# cannot reproduce the system debug session required by UI tools.
attempts=0
while [ "$attempts" -lt 60 ]; do
  network_ready=false
  old_ifs=$IFS
  IFS=,
  for rule in $ALLOWED; do
    interface=${rule%%@*}
    case "$interface" in ''|*[!A-Za-z0-9_.-]*) echo "invalid HDC interface rule" >&2; exit 1 ;; esac
    if ip -4 -o addr show dev "$interface" 2>/dev/null | grep -q ' inet '; then
      network_ready=true
    fi
  done
  IFS=$old_ifs
  if [ "$network_ready" = true ]; then
    iptables -N ALTHDC_HDC 2>/dev/null || true
    iptables -F ALTHDC_HDC
    while iptables -D INPUT -i wt0 -p tcp --dport "$PORT" -j ACCEPT 2>/dev/null; do :; done
    while iptables -D INPUT ! -i wt0 -p tcp --dport "$PORT" -j DROP 2>/dev/null; do :; done
    iptables -C INPUT -j ALTHDC_HDC 2>/dev/null \
      || iptables -I INPUT 1 -j ALTHDC_HDC
    old_ifs=$IFS
    IFS=,
    for rule in $ALLOWED; do
      interface=${rule%%@*}
      source=${rule#*@}
      [ "$source" = "$rule" ] && source=
      case "$interface" in ''|*[!A-Za-z0-9_.-]*) echo "invalid HDC interface rule" >&2; exit 1 ;; esac
      if [ -n "$source" ]; then
        case "$source" in *[!0-9./]*) echo "invalid HDC source CIDR" >&2; exit 1 ;; esac
        iptables -A ALTHDC_HDC -i "$interface" -s "$source" -p tcp --dport "$PORT" -j ACCEPT
      else
        iptables -A ALTHDC_HDC -i "$interface" -p tcp --dport "$PORT" -j ACCEPT
      fi
    done
    IFS=$old_ifs
    iptables -A ALTHDC_HDC -p tcp --dport "$PORT" -j DROP
    iptables -A ALTHDC_HDC -j RETURN
    param set persist.hdc.port "$PORT"
    param set persist.hdc.mode tcp
    exec /bin/sh -c 'while :; do sleep 3600; done'
  fi
  sleep 5
  attempts=$((attempts + 1))
done
echo "NetBird wt0 not ready after 300 seconds" >&2
exit 1
