#!/usr/bin/env python3
"""Loopback-only nc relay for hosts where adb lacks LAN permission.

TLS and pairing remain end-to-end between adb and the daemon. No keys or
plaintext protocol data are interpreted by this relay.
"""
import argparse
import socket
import subprocess
import threading

parser = argparse.ArgumentParser()
parser.add_argument("host")
parser.add_argument("port", type=int)
parser.add_argument("--listen", type=int, required=True)
args = parser.parse_args()


def serve(client):
    with client:
        process = subprocess.Popen(
            ["/usr/bin/nc", args.host, str(args.port)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        )

        def upload():
            try:
                while True:
                    data = client.recv(65536)
                    if not data:
                        break
                    process.stdin.write(data)
                    process.stdin.flush()
            except (OSError, BrokenPipeError):
                pass
            finally:
                process.stdin.close()

        thread = threading.Thread(target=upload, daemon=True)
        thread.start()
        try:
            while True:
                data = process.stdout.read1(65536)
                if not data:
                    break
                client.sendall(data)
        except OSError:
            pass
        finally:
            client.shutdown(socket.SHUT_RDWR)
            process.terminate()
            process.wait()


with socket.socket() as listener:
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(("127.0.0.1", args.listen))
    listener.listen(8)
    print(f"127.0.0.1:{args.listen} -> {args.host}:{args.port}", flush=True)
    while True:
        client, _ = listener.accept()
        threading.Thread(target=serve, args=(client,), daemon=True).start()
