#!/bin/sh
set -eu
PATH=/bin:/system/bin:/usr/bin:/vendor/bin
export PATH
PORT=${ALTHDC_HDC_PORT:-9711}
CONFIG=${ALTHDC_HDC_CONFIG:-/data/local/althdc/hdc-allow.conf}
CHECK_INTERVAL=${ALTHDC_HDC_CHECK_INTERVAL:-30}
case "$PORT" in ''|*[!0-9]*) echo "invalid HDC port" >&2; exit 1 ;; esac
case "$CHECK_INTERVAL" in ''|*[!0-9]*) echo "invalid HDC check interval" >&2; exit 1 ;; esac

load_config() {
  file_allowed=$(sed -n 's/^allowed=//p' "$CONFIG" 2>/dev/null | head -n 1 || true)
  file_wifi_cidr=$(sed -n 's/^wifi_cidr=//p' "$CONFIG" 2>/dev/null | head -n 1 || true)
  file_wifi_bssid=$(sed -n 's/^wifi_bssid=//p' "$CONFIG" 2>/dev/null | head -n 1 || true)
  ALLOWED=${ALTHDC_HDC_ALLOWED:-${file_allowed:-wt0}}
  WIFI_CIDR=${ALTHDC_HDC_WIFI_CIDR:-${file_wifi_cidr:-}}
  WIFI_BSSID=${ALTHDC_HDC_WIFI_BSSID:-${file_wifi_bssid:-}}
}

wifi_bssid_matches() {
  expected=$1
  current_ssid=$(hidumper -s WifiDevice 2>/dev/null \
    | sed -n 's/^[[:space:]]*Connection.ssid: //p' | head -n 1)
  [ -n "$current_ssid" ] || return 1
  actual=$(grep -F -B12 "ssid=\"$current_ssid\"" \
    /data/service/el1/public/wifi/device_config.conf 2>/dev/null \
    | sed -n 's/^[[:space:]]*bssid=//p' | tail -n 1)
  [ "$actual" = "$expected" ]
}

# Configure the system hdcd used by USB HDC. A second HDC protocol server
# cannot reproduce the system debug session required by UI tools.
last_fingerprint=
while :; do
  load_config
  network_ready=false
  address_state=
  old_ifs=$IFS
  IFS=,
  for rule in $ALLOWED; do
    interface=${rule%%@*}
    case "$interface" in ''|*[!A-Za-z0-9_.-]*) echo "invalid HDC interface rule" >&2; exit 1 ;; esac
    addresses=$(ip -4 -o addr show dev "$interface" 2>/dev/null || true)
    address_state="$address_state|$interface:$addresses"
    if printf '%s\n' "$addresses" | grep -q ' inet '; then
      network_ready=true
    fi
  done
  IFS=$old_ifs

  wifi_state=
  old_ifs=$IFS
  IFS=,
  for rule in $ALLOWED; do
    interface=${rule%%@*}
    source=${rule#*@}
    [ "$source" = "$rule" ] && source=
    bssid=${source#*#}
    [ "$bssid" = "$source" ] && bssid=
    if [ "$interface" = wlan0 ] && [ -z "$bssid" ] && [ -n "$WIFI_BSSID" ]; then
      bssid=$WIFI_BSSID
      [ -n "$source" ] || source=$WIFI_CIDR
    fi
    if [ -n "$bssid" ]; then
      case "$bssid" in
        ??\:??\:??\:??\:??\:??) ;;
        *) echo "invalid HDC Wi-Fi BSSID" >&2; exit 1 ;;
      esac
      bssid_matches=false
      if wifi_bssid_matches "$bssid"; then
        bssid_matches=true
      fi
      wifi_state="$wifi_state|$interface:$source:$bssid:$bssid_matches"
    fi
  done
  IFS=$old_ifs
  fingerprint="$ALLOWED|$WIFI_CIDR|$WIFI_BSSID|$address_state|$wifi_state"
  if [ "$fingerprint" = "$last_fingerprint" ]; then
    sleep "$CHECK_INTERVAL"
    continue
  fi
  last_fingerprint=$fingerprint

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
      bssid=${source#*#}
      [ "$bssid" = "$source" ] && bssid=
      if [ "$interface" = wlan0 ] && [ -z "$bssid" ] && [ -n "$WIFI_BSSID" ]; then
        bssid=$WIFI_BSSID
        [ -n "$source" ] || source=$WIFI_CIDR
      fi
      if [ -n "$bssid" ]; then
        case "$bssid" in
          ??\:??\:??\:??\:??\:??) ;;
          *) echo "invalid HDC Wi-Fi BSSID" >&2; exit 1 ;;
        esac
        wifi_bssid_matches "$bssid" || continue
        source=${source%%#*}
      fi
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
  if [ "$network_ready" = true ]; then
    current_port=$(param get persist.hdc.port 2>/dev/null | sed 's/[[:space:]]*$//' || true)
    [ "$current_port" = "$PORT" ] || param set persist.hdc.port "$PORT"
    current_mode=$(param get persist.hdc.mode 2>/dev/null | sed 's/[[:space:]]*$//' || true)
    [ "$current_mode" = tcp ] || param set persist.hdc.mode tcp
  fi
  sleep "$CHECK_INTERVAL"
done
