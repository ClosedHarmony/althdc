# HarmonyOS root deployment

This entry point runs the altdb protocol implementation from a root HDC shell.
HarmonyOS does not provide KernelSU module lifecycle hooks, so the daemon is
placed under `/data/local/althdc` and launched explicitly from HDC or an
engineering-device init hook.

Build an ARM64 Android ELF with the project build instructions, then deploy it:

```sh
HDC=/path/to/hdc ALTHDC_BINARY=target/aarch64-linux-android/release/altdb \
  harmony/deploy-hdc.sh
```

Start the daemon as root:

```sh
hdc shell 'ALTHDC_STANDALONE=1 ALTHDC_DIR=/data/local/althdc \
  setsid /data/local/althdc/bin/althdc daemon \
  >/data/local/althdc/run/daemon.log 2>&1 </dev/null &'
```

The existing TLS pairing and standard `adb pair` / `adb connect` protocol are
kept. The HarmonyOS build uses the existing `/dev/net/tun` and root socket
capabilities and does not modify the system `adbd` process.
