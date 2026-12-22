# Network HDC deployment

The network endpoint uses the device's existing `/system/bin/hdcd`, the same
daemon used by USB HDC. The service wrapper configures native TCP mode and does
not start a second protocol implementation.

This is required for full parity. Shell, PTY, UI injection, screenshots, layout
dumps, file transfer, port forwarding, install and future HDC features all use
the system debug session created by `hdcd`.

## Security

Native `hdcd` owns HDC authentication, authorization, SELinux domain, root
policy and feature controls. Use the SDK's normal `.harmony/hdckey` key and the
device's standard HDC authorization flow. The old prototype PEM file is not a
native HDC key and must not be copied into the system key store.

The wrapper sets `persist.hdc.port` and `persist.hdc.mode=tcp`. System init
then restarts `hdcd` using the device configuration. The wrapper does not add
an authentication bypass, modify SELinux policy or create a second root shell
service. Root access follows the device's existing HDC root policy and `smode`
state.

## Launch

The managed unit runs:

```sh
sh /data/local/althdc/run-hdc.sh
```

The default endpoint is:

```sh
hdc tconn NETBIRD_IP:9711
hdc -t NETBIRD_IP:9711 shell 'id; uname -a'
```

The wrapper waits for a configured interface before enabling TCP mode.
`hdcd` owns the listener lifecycle. If NetBird is recreated, restart the
wrapper service to apply the same fixed port after the interface returns.
Native `hdcd` binds `0.0.0.0` on this device, so the wrapper also installs an
idempotent firewall chain. The default accepts TCP 9711 only on `wt0` and drops
the same port on every other input interface. HDC authentication remains
controlled by the native daemon.

To allow a private Wi-Fi subnet as well, set the unit environment to a
comma-separated allowlist. An optional `@CIDR` limits the source range.

```json
"ALTHDC_HDC_CONFIG": "/data/local/althdc/hdc-allow.conf"
```

Edit `harmony/hdc-allow.conf` to change the allowlist. `wifi_bssid` binds the rule
to one physical access point. The wrapper
reads the current SSID and BSSID from the device Wi-Fi configuration before
adding the rule. If the phone associates with another AP, the rule is omitted
and NetBird remains the only allowed path. Keep the CIDR specific to a trusted
network. Do not use `wlan0` without a BSSID. The wrapper checks the network state
every 30 seconds by default and rebuilds the firewall chain only when the
allowlist, interface address, or associated BSSID changes. Leaving A919 removes
the Wi-Fi rule and reconnecting to the same BSSID restores it automatically.
Set `ALTHDC_HDC_CHECK_INTERVAL` to change the interval when a faster response is
needed.

## Verified on the target device

With SDK HDC 3.2.0f over NetBird, native TCP mode was verified for

- authenticated `tconn`
- root shell and interactive PTY
- file send and receive
- `uitest uiInput`
- `uitest screenCap`
- `uitest dumpLayout`
- native HDC port forwarding
- reverse port forwarding
- `hilog -x`
- mDNS discovery command startup

The same device and host completed these operations through USB HDC. Both
transports now use the same `hdcd` implementation, authentication state and
command dispatch path.

The target has no `stty` executable, so terminal resize could not be exercised
through a device shell command. No HAP package was present in the workspace, so
install was compared with the same invalid-package input over USB and network,
and both returned the same package-not-found error. `jpid` returned no
debuggable process on this idle device. mDNS returned zero discovered devices,
which is expected because the endpoint is on NetBird rather than a LAN
broadcast domain.

This development image reports `const.hdc.secure=0` and rejects changing that
read-only parameter. Native `hdcd` therefore follows the image's official
development-mode authentication behavior. The wrapper does not set an auth
bypass and cannot strengthen a read-only system security parameter.

## Legacy Rust backend

`src/hdc.rs` and `src/bin/althdc-hdc.rs` remain as an experimental standalone
protocol implementation for research and tests. The managed network service
does not launch them because a user-space replacement cannot reproduce the
system HDC session semantics needed by UI and system tools.
