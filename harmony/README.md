# HarmonyOS root deployment

For the independent **HDC wire-protocol backend**, see [HDC.md](HDC.md).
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
compatibility. The independent daemon does not use or alter system `hdcd`.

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
