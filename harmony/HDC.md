# Independent HDC backend (prototype)

`althdc-hdc` implements HDC TCP framing, host-key authentication, command
shells and narrowly scoped capture forwarding directly on the **outer HarmonyOS
host**, not the Android/ANCO container.
It is separate from the existing TLS ADB daemon; both can coexist.

## Build

```sh
sh harmony/build.sh
```

Output: `target/aarch64-unknown-linux-ohos/release/althdc-hdc`.

## Authentication and transport

- Pre-authorize an OpenSSL PEM public key in a root-owned, non-group/world-
  writable file. Private keys stay on the host computer.
- The official host proves possession using RSA-PSS/SHA-512 with a 64-byte
  salt. Unpinned keys, invalid signatures and commands before authentication
  are rejected. Legacy unauthenticated HDC mode is not supported.
- Listeners are restricted to loopback or an existing `wt0` IPv4 address.
  Overlay listeners use interface binding and ingress filtering so the socket
  cannot accidentally be reached through the physical Wi-Fi interface.
- HDC is not itself TLS-encrypted in this prototype. Use the encrypted NetBird
  overlay for non-loopback connections; never expose it directly on the LAN.
- Shell mode binds its listener as root, then drops to UID 2000, clears
  capabilities, and sets `no_new_privs`. Explicit `--root` mode keeps the
  authenticated HDC service and its command shells at UID 0.

The SDK's `hdc keygen` can produce a legacy encoded `.pub` file. If necessary,
export the matching PEM public key with `openssl pkey -in PRIVATE_KEY -pubout`.
The modern SDK host's `.harmony/hdckey.pub` must contain the matching PEM for
RSA-PSS authentication. Back up an existing host key before changing its format.

## Device launch

```sh
/data/local/althdc/bin/althdc-hdc \
  NETBIRD_IP:9711 /data/local/althdc/hdc/authorized.pub
```

The direct command above starts the shell-mode backend. To expose root shells
through this authenticated, pre-authorized HDC endpoint, enable the explicit
root deployment mode:

```sh
/data/local/althdc/bin/althdc-hdc \
  NETBIRD_IP:9711 /data/local/althdc/hdc/authorized.pub --root
```

The managed `althdc-hdc` unit enables this mode with
`ALTHDC_HDC_ROOT=true`. Only hosts whose PEM key is already authorized can
authenticate. The root choice applies to every command shell on that
endpoint, so keep the listener on the encrypted NetBird interface and treat
the authorized key as a root credential.

Host:

```sh
hdc tconn NETBIRD_IP:9711
hdc -t NETBIRD_IP:9711 shell 'id; uname -a'
```

This does not set `persist.hdc.*`, read system HDC authorization keys, start
system TCP debugging, or proxy through the Android container.

## Verified and remaining work

Verified on HarmonyOS 7 with SDK HDC 3.2.0f: authenticated `tconn`, command
shells over NetBird, and namespace identity matching PID 1. A loopback HDC
forward was used only during initial protocol testing, not for the final
NetBird connection.

All 52 library tests pass on the actual device, including framing limits,
duplicate fields, varint overflow, pre-auth command rejection, and unknown
host-key rejection. Android-target metadata checking also passes.

## Capture forwarding

The forward-slave protocol supports only the known SDK capture/input endpoints
`scrcpy_grpc_socket` and `uitest_socket`:

```sh
hdc -t NETBIRD_IP:9711 fport tcp:LOCAL_PORT localabstract:scrcpy_grpc_socket
```

No arbitrary device nodes, filesystem sockets, TCP destinations or reverse
listeners are accepted. Requests are processed only after host-key authentication.
Channel/context IDs are checked, context/read-thread counts are bounded to 16
per session, frames are serialized through one writer, and socket shutdown
cancels a closed channel. Writes and connection setup are time-bounded.

Verified with standard SDK HDC: capability check, activation, bidirectional gRPC
stream transport, channel cleanup and a decodable 1256x2760 H.264 recording of
the real Settings app over NetBird. `harmirror --video-hdc-target` uses this
path. Initial SDK deployment still needs the system HDC file-transfer path;
this is not a claim of fully wireless initialization.

`harmony/run-hdc.sh` and `harmony/althdc-hdc.unit.json` are supervisor templates:
the wrapper waits for `wt0`, then executes the unprivileged HDC backend. Do not
enable this unit until the manually launched instance has been stopped.
If NetBird recreates `wt0`, restart the HDC service to refresh interface binding.

Still unsupported: file transfer, general forwarding, app installation, hot key
reload, mDNS/UDP discovery, and negotiated
HDC TCP encryption. Unsupported commands are rejected. Command output is
bounded to 1 MiB and execution to 20 seconds; stdout/stderr are collected, not
streamed. Interactive shell uses a PTY and streams shell data. This remains a
development backend, not a complete replacement for hdcd.
