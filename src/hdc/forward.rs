//! Minimal authenticated HDC forward-slave protocol for the capture socket.
//! Reference: OpenHarmony developtools_hdc src/common/forward.cpp.
use super::Packet;
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{Shutdown, TcpStream},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::net::UnixStream,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

pub type Writer = Arc<Mutex<TcpStream>>;
const CAPTURE: &str = "localabstract:scrcpy_grpc_socket";

fn permitted(name: &str) -> bool {
    name == CAPTURE || name == "localabstract:uitest_socket"
}

pub fn send(writer: &Writer, packet: Packet) -> Result<()> {
    packet.write(
        &mut *writer
            .lock()
            .map_err(|_| anyhow::anyhow!("HDC writer poisoned"))?,
    )
}

fn target(payload: &[u8]) -> Result<(u32, &str)> {
    ensure!(
        payload.len() > 12 && payload.len() <= 256,
        "invalid HDC forward request"
    );
    let id = u32::from_be_bytes(payload[..4].try_into()?);
    ensure!(payload[4..12] == [0; 8], "unsupported forward options");
    let bytes = payload[12..]
        .strip_suffix(&[0])
        .ok_or_else(|| anyhow::anyhow!("missing forward terminator"))?;
    let name = std::str::from_utf8(bytes)?;
    ensure!(
        id != 0 && permitted(name),
        "only SDK capture and input sockets may be forwarded"
    );
    Ok((id, name))
}

fn endpoint(name: &str) -> Result<UnixStream> {
    ensure!(permitted(name), "unapproved forwarding endpoint");
    let (address, len) = crate::unix::network::unix_address(name)?;
    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    ensure!(fd >= 0, "capture socket creation failed");
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let result = unsafe {
        libc::connect(
            fd.as_raw_fd(),
            (&address as *const libc::sockaddr_un).cast(),
            len,
        )
    };
    if result < 0 {
        let error = std::io::Error::last_os_error();
        ensure!(
            matches!(error.raw_os_error(), Some(libc::EINPROGRESS)),
            "capture socket connect failed: {error}"
        );
        let mut p = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        ensure!(
            unsafe { libc::poll(&mut p, 1, 5000) } > 0,
            "capture socket connect timeout"
        );
        let mut error: libc::c_int = 0;
        let mut length = std::mem::size_of_val(&error) as libc::socklen_t;
        ensure!(
            unsafe {
                libc::getsockopt(
                    fd.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_ERROR,
                    (&mut error as *mut libc::c_int).cast(),
                    &mut length,
                )
            } == 0
                && error == 0,
            "capture socket connect rejected"
        );
    }
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    ensure!(
        flags >= 0
            && unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) }
                == 0,
        "capture socket blocking mode failed"
    );
    let stream = UnixStream::from(fd);
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    Ok(stream)
}

struct Context {
    socket: UnixStream,
}
impl Drop for Context {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

pub struct Forwarding {
    writer: Writer,
    sockets: BTreeMap<(u32, u32), Context>,
    readers: Arc<AtomicUsize>,
}
impl Forwarding {
    pub fn new(writer: Writer) -> Self {
        Self {
            writer,
            sockets: BTreeMap::new(),
            readers: Arc::new(AtomicUsize::new(0)),
        }
    }
    pub fn close_channel(&mut self, channel: u32) {
        self.sockets.retain(|(ch, _), _| *ch != channel);
    }
    fn reply(&self, channel: u32, id: u32, command: u32, bytes: &[u8]) -> Result<()> {
        let mut body = id.to_be_bytes().to_vec();
        body.extend_from_slice(bytes);
        send(
            &self.writer,
            Packet {
                channel,
                command,
                body,
            },
        )
    }
    pub fn dispatch(&mut self, packet: Packet) -> Result<()> {
        let channel = packet.channel;
        match packet.command {
            2501 => {
                let (id, _) = target(&packet.body)?;
                // Capability check only: do not consume the capture daemon's
                // single client before the host activates a connection.
                self.reply(channel, id, 2502, &[1])
            }
            2503 => {
                let (id, name) = target(&packet.body)?;
                ensure!(
                    self.sockets.len() < 16 && self.readers.load(Ordering::Acquire) < 16,
                    "too many HDC forwards"
                );
                ensure!(
                    !self.sockets.contains_key(&(channel, id)),
                    "duplicate HDC forward context"
                );
                let socket = match endpoint(name) {
                    Ok(socket) => socket,
                    Err(_) => return self.reply(channel, id, 2506, &[]),
                };
                let mut reader = socket.try_clone()?;
                self.sockets.insert((channel, id), Context { socket });
                self.reply(channel, id, 2504, &[])?;
                let writer = self.writer.clone();
                let count = self.readers.clone();
                count.fetch_add(1, Ordering::AcqRel);
                std::thread::spawn(move || {
                    let mut buffer = [0u8; 49152];
                    loop {
                        match reader.read(&mut buffer) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let mut body = id.to_be_bytes().to_vec();
                                body.extend_from_slice(&buffer[..n]);
                                if send(
                                    &writer,
                                    Packet {
                                        channel,
                                        command: 2505,
                                        body,
                                    },
                                )
                                .is_err()
                                {
                                    break;
                                }
                            }
                        }
                    }
                    let _ = reader.shutdown(Shutdown::Both);
                    let _ = send(
                        &writer,
                        Packet {
                            channel,
                            command: 2506,
                            body: id.to_be_bytes().to_vec(),
                        },
                    );
                    count.fetch_sub(1, Ordering::AcqRel);
                });
                Ok(())
            }
            2505 => {
                ensure!(
                    packet.body.len() > 4 && packet.body.len() <= 128 * 1024,
                    "invalid forward data size"
                );
                let id = u32::from_be_bytes(packet.body[..4].try_into()?);
                let context = self
                    .sockets
                    .get_mut(&(channel, id))
                    .ok_or_else(|| anyhow::anyhow!("unknown HDC forward context"))?;
                if context.socket.write_all(&packet.body[4..]).is_err() {
                    self.sockets.remove(&(channel, id));
                    self.reply(channel, id, 2506, &[])?;
                }
                Ok(())
            }
            2506 => {
                ensure!(packet.body.len() == 4, "invalid forward free request");
                let id = u32::from_be_bytes(packet.body[..4].try_into()?);
                self.sockets.remove(&(channel, id));
                Ok(())
            }
            _ => anyhow::bail!("unsupported forwarding command"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(name: &str) -> Vec<u8> {
        let mut b = 7u32.to_be_bytes().to_vec();
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        b
    }
    #[test]
    fn capture_only() {
        assert_eq!(target(&request(CAPTURE)).unwrap(), (7, CAPTURE));
        assert_eq!(
            target(&request("localabstract:uitest_socket")).unwrap(),
            (7, "localabstract:uitest_socket")
        );
        for name in [
            "tcp:5555",
            "localabstract:other",
            "localfilesystem:/data/secret",
            "localabstract:harmirror_control_spoofed",
        ] {
            assert!(target(&request(name)).is_err());
        }
    }
    #[test]
    fn rejects_malformed() {
        let mut b = request(CAPTURE);
        b.pop();
        assert!(target(&b).is_err());
        assert!(target(&[0; 12]).is_err());
        let mut b = request(CAPTURE);
        b[4] = 1;
        assert!(target(&b).is_err());
    }

    #[test]
    fn writes_only_to_matching_channel_and_frees_context() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let mut forwarding = Forwarding::new(Arc::new(Mutex::new(stream)));
        let (local, mut peer) = UnixStream::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        forwarding
            .sockets
            .insert((42, 7), Context { socket: local });
        let mut body = 7u32.to_be_bytes().to_vec();
        body.extend_from_slice(b"grpc");
        assert!(
            forwarding
                .dispatch(Packet {
                    channel: 99,
                    command: 2505,
                    body: body.clone()
                })
                .is_err()
        );
        forwarding
            .dispatch(Packet {
                channel: 42,
                command: 2505,
                body,
            })
            .unwrap();
        let mut bytes = [0; 4];
        peer.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"grpc");
        forwarding.close_channel(42);
        assert!(forwarding.sockets.is_empty());
        assert_eq!(peer.read(&mut bytes).unwrap(), 0);
    }
}
