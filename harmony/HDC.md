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

The wrapper waits for the NetBird `wt0` interface before enabling TCP mode.
`hdcd` owns the listener lifecycle. If NetBird is recreated, restart the
wrapper service to apply the same fixed port after the interface returns.
On the verified device, native `hdcd` binds `0.0.0.0`, so waiting for `wt0` does
not restrict inbound traffic to that interface. HDC authentication remains
required. An interface-only boundary would require a device firewall rule or a
native `hdcd` change.

## Verified on the target device

With SDK HDC 3.2.0f over NetBird, native TCP mode was verified for

- authenticated `tconn`
- root shell and interactive PTY
- file send and receive
- `uitest uiInput`
- `uitest screenCap`
- `uitest dumpLayout`
- native HDC port forwarding

The same device and host completed these operations through USB HDC. Both
transports now use the same `hdcd` implementation, authentication state and
command dispatch path.

## Legacy Rust backend

`src/hdc.rs` and `src/bin/althdc-hdc.rs` remain as an experimental standalone
protocol implementation for research and tests. The managed network service
does not launch them because a user-space replacement cannot reproduce the
system HDC session semantics needed by UI and system tools.
