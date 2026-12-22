# HarmonyOS root deployment

For the **native HDC network deployment**, see [HDC.md](HDC.md).
For a distinct ADB endpoint into the **Android container**, see
[CONTAINER-ADB.md](CONTAINER-ADB.md).
The commands below describe the existing ADB/TLS backend.

This entry point runs the altdb protocol implementation from a root HDC shell.
HarmonyOS does not provide KernelSU module lifecycle hooks, so the daemon is
placed under `/data/local/althdc` and launched explicitly from HDC or an
engineering-device init hook.

Build with Rust's native OHOS target, then deploy it:

```sh
sh harmony/build.sh
HDC=/path/to/hdc sh harmony/deploy-hdc.sh
```

Start the daemon as root:

```sh
hdc shell 'ALTHDC_DIR=/data/local/althdc \
  setsid /data/local/althdc/bin/althdc daemon \
  >/data/local/althdc/run/daemon.log 2>&1 </dev/null &'
```

The existing TLS pairing and standard `adb pair` / `adb connect` protocol are
kept. This is **ADB, not HDC**: the fork name does not imply HDC wire-protocol
compatibility. Network HDC uses the system `hdcd` so it remains behaviorally
identical to USB HDC.

The OHOS build selects the standalone platform at compile time. Its supervisor
requires root, the network worker drops to UID 2000 with no capabilities and
`no_new_privs`, and shell services start as UID 2000. Root services require the
root-only configuration switch and an authenticated `adb root` request. The
existing SELinux context is retained; no policies or system settings are changed.

If macOS denies LAN access to `adb` (its server log reports "No route to host"
while `nc` works), grant it Local Network access in System Settings. A lab-only
fallback is the loopback `host-relay.py` helper; TLS stays end-to-end:

```sh
python3 harmony/host-relay.py DEVICE_IP PAIR_PORT --listen 14441
adb pair 127.0.0.1:14441
```

Start another relay for the connection port and use `adb connect` on that
loopback port. Never expose this host relay on a non-loopback address.

## Listening on NetBird as well as Wi-Fi

With no `interfaces` configured, the daemon binds Wi-Fi interfaces only. Name
them explicitly to add a NetBird overlay. mDNS stays off the tunnel because it
is not link-local:

```json
{"enabled":true,"backend":"tcp","port_mode":"fixed","fixed_port":39173,
 "mdns_enabled":true,"interfaces":["wlan0","wt0"],"private_pts":false,
 "allow_adb_root":true}
```

Apply it with `althdc ctl --request <base64url of {"op":"configure","config":…}>`
as root, or write `config.json` before a start, then
`adb connect NETBIRD_IP:39173`. The worker restarts once whenever `wt0` appears
or disappears, for example at boot when NetBird logs in.

## Idle cost

The supervisor, the network worker and every transport wait in `poll` for a
descriptor or for the next real deadline: authentication, pairing, stream
open/close, service close, mDNS announcement and the 2 s interface refresh.
An idle daemon and worker take no scheduler ticks. The fixed 10–100 ms
intervals they replaced cost about 3 % of a core plus 0.3 % per idle
connection, and interface traits are now read from sysfs once per interface
index.

A process started from the daemon's own ADB shell that must outlive the
session needs `setsid` and a session that stays open briefly (`… & sleep 1.5`).
The service kills its process group when the session ends, which also catches
a background job that has not left the group yet.
