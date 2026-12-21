# Android-container ADB relay

Three separate endpoints:

| Service | Environment | Endpoint |
| --- | --- | --- |
| althdc TLS ADB | Outer HarmonyOS | Configured altdb connection port |
| althdc-hdc | Outer HarmonyOS | NetBird IP:9711 |
| anco-adb-relay | Android 16 container | Host loopback:5556 -> container loopback:5555 |

On the test device, the container `adbd` listens on `[::]:5555`, with IPv4
loopback supported. `service.adb.tcp.port` and `persist.adb.tcp.port` are empty;
the socket table, not these properties, establishes the actual port.

Build all binaries with `sh harmony/build.sh`. Start the relay as root:

```sh
/data/local/althdc/bin/anco-adb-relay CONTAINER_ZYGOTE_PID 127.0.0.1:5556 5555
```

The parent binds only loopback or a verified NetBird `wt0` address. It creates
one child per connection, enters the container network namespace in that child,
then drops root and capabilities before forwarding any bytes. Mount namespaces
are not changed. ADB authentication remains end-to-end with the container's
`adbd`; this relay neither accepts keys nor bypasses authentication.

Local host connection through USB HDC:

```sh
hdc -t USB_SERIAL fport tcp:5038 tcp:5556
adb connect 127.0.0.1:5038
adb -s 127.0.0.1:5038 shell 'getprop ro.build.version.release; id'
```

The current Mac test server is isolated on port 5041, so add `adb -P 5041` to
the commands when using that server. Other ADB servers and devices are untouched.

For direct NetBird use, bind the relay to its overlay address instead of
loopback, then use `adb connect NETBIRD_IP:5556`. This is a supported bind mode
but has not yet been validated end-to-end on the test device. Never bind to
`0.0.0.0` or the physical Wi-Fi address.

## Authorization and container sleep

**Coexistence regression:** the user later reported immediate exits of Android
applications after the relay/freezer tests. Stopping and disabling the relay,
then thawing the container cgroups, restored normal app use. These interventions
were combined, so neither the relay nor manual freezing is isolated as the sole
cause. A subsequent controlled test left freezer state untouched and started
the relay alone: the user confirmed applications worked with ADB connected,
including backgrounding and reopening them. Android 16 shell and 1 MiB
push/pull also passed during that test. This supports using the transparent
relay without freezer manipulation, but does not prove the original cause.
At the user's request the managed relay is boot-enabled since 2026-12-22; the
wrapper waits for `zygote64` and consumes no crash budget while Android is
closed. Do not manipulate freezer state automatically; long-term unattended
coexistence and platform-driven suspend/resume still require further
observation.

The Mac ADB public key was appended to the container's existing `adb_keys`
after backing it up; only container `adbd` was restarted. Authentication then
succeeded. The private key stayed on the Mac.

The final native relay build also passed a 1 MiB binary push/pull comparison
against the container's real adbd. No custom file-transfer protocol is involved:
the relay transparently carries the standard ADB sync protocol.

The device freezes the Android container when idle. Both its parent cgroup
and `container_shutdown` can be `FROZEN`. TCP connections may establish while
the frozen `adbd` cannot accept or respond, resulting in an offline connection.
Process existence alone is not evidence the container is executing.

Validation temporarily thawed only those two container cgroups, verified ADB
authentication and an Android 16 shell (`u:r:aoco_shell:s0`, distinct mount
namespace, `/system/bin/pm`), then restored both original frozen states. The
relay does **not** thaw or keep the container awake. Prefer opening an Android
app to let the platform wake it normally.

`run-container-adb.sh` waits for zygote without consuming the supervisor's crash
budget, then executes the relay. The relay checks target command identity and
network namespace once per second while idle. If the PID disappears or its
namespace changes, it exits so `hsvc` restarts the wrapper and discovers the
new container. It does not keep the container awake.

If `adb` becomes offline while Android is idle, first open an actual Android
app through Zhuoyitong, let the platform wake it, then reconnect ADB. Do not
treat offline ADB as grounds to restart Android or thaw its cgroups. The
supervisor's `running` status describes the relay process, not adbd readiness.
