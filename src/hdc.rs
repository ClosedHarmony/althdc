//! Bounded HDC TCP framing and authenticated command-shell prototype.
//! Wire format reference: OpenHarmony developtools_hdc, Apache-2.0,
//! src/common/{session,serial_struct,define_enum}.h and auth.cpp.

use anyhow::{Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const MAX_PAYLOAD: usize = 1024 * 1024;
const HANDSHAKE: u32 = 1;
const CLOSE: u32 = 2;
const ECHO_RAW: u32 = 10;
const EXECUTE: u32 = 1001;
const SHELL_INIT: u32 = 2000;
const SHELL_DATA: u32 = 2001;
mod forward;

unsafe extern "C" {
    fn althdc_hdc_verify(
        pem: *const u8,
        pem_len: usize,
        token: *const u8,
        token_len: usize,
        sig: *const u8,
        sig_len: usize,
    ) -> libc::c_int;
}

#[derive(Debug, PartialEq)]
pub struct Packet {
    pub channel: u32,
    pub command: u32,
    pub body: Vec<u8>,
}

fn varint(data: &mut &[u8]) -> Result<u64> {
    let mut n = 0u64;
    for shift in (0..70).step_by(7) {
        ensure!(!data.is_empty(), "truncated varint");
        let b = data[0];
        *data = &data[1..];
        ensure!(shift != 63 || b <= 1, "overflowing varint");
        n |= u64::from(b & 127) << shift;
        if b & 128 == 0 {
            return Ok(n);
        }
    }
    bail!("invalid varint")
}
fn put_varint(out: &mut Vec<u8>, mut n: u64) {
    while n >= 128 {
        out.push((n as u8 & 127) | 128);
        n >>= 7;
    }
    out.push(n as u8);
}
#[derive(Debug)]
enum Field {
    Number(u64),
    Bytes(Vec<u8>),
}
fn fields(mut data: &[u8]) -> Result<BTreeMap<u32, Field>> {
    let mut result = BTreeMap::new();
    while !data.is_empty() {
        ensure!(result.len() < 32, "too many fields");
        let tag = varint(&mut data)?;
        let id = u32::try_from(tag >> 3)?;
        ensure!(id > 0, "invalid protobuf field");
        let value = match tag & 7 {
            0 => Field::Number(varint(&mut data)?),
            2 => {
                let len = usize::try_from(varint(&mut data)?)?;
                ensure!(len <= data.len(), "truncated protobuf bytes");
                let value = Field::Bytes(data[..len].to_vec());
                data = &data[len..];
                value
            }
            _ => bail!("unsupported wire type"),
        };
        ensure!(result.insert(id, value).is_none(), "duplicate field");
    }
    Ok(result)
}
fn number(f: &BTreeMap<u32, Field>, id: u32) -> Result<u32> {
    match f.get(&id) {
        Some(Field::Number(n)) => Ok(u32::try_from(*n)?),
        None => Ok(0),
        _ => bail!("expected number"),
    }
}
fn bytes(f: &BTreeMap<u32, Field>, id: u32) -> Result<&[u8]> {
    match f.get(&id) {
        Some(Field::Bytes(v)) => Ok(v),
        None => Ok(&[]),
        _ => bail!("expected bytes"),
    }
}
fn put_number(out: &mut Vec<u8>, id: u32, n: u32) {
    put_varint(out, u64::from(id << 3));
    put_varint(out, u64::from(n));
}
fn put_bytes(out: &mut Vec<u8>, id: u32, data: &[u8]) {
    put_varint(out, u64::from(id << 3 | 2));
    put_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}
impl Packet {
    pub fn read(r: &mut impl Read) -> Result<Self> {
        let mut h = [0u8; 11];
        r.read_exact(&mut h)?;
        ensure!(
            &h[..2] == b"HW" && h[2..4] == [0, 0] && h[4] == 1,
            "invalid HDC header"
        );
        let plen = usize::from(u16::from_be_bytes([h[5], h[6]]));
        let len = u32::from_be_bytes(h[7..11].try_into()?) as usize;
        ensure!(
            plen > 0 && plen <= 256 && len <= MAX_PAYLOAD,
            "HDC frame exceeds limit"
        );
        let mut p = vec![0; plen];
        r.read_exact(&mut p)?;
        let f = fields(&p)?;
        ensure!(number(&f, 4)? == 9, "invalid HDC verification code");
        let mut body = vec![0; len];
        r.read_exact(&mut body)?;
        let checksum = number(&f, 3)?;
        ensure!(
            checksum == 0
                || checksum == u32::from(body.iter().fold(0u8, |a, b| a.wrapping_add(*b))),
            "HDC checksum mismatch"
        );
        Ok(Self {
            channel: number(&f, 1)?,
            command: number(&f, 2)?,
            body,
        })
    }
    pub fn write(&self, w: &mut impl Write) -> Result<()> {
        ensure!(self.body.len() <= MAX_PAYLOAD, "HDC output exceeds limit");
        let mut p = vec![];
        put_number(&mut p, 1, self.channel);
        put_number(&mut p, 2, self.command);
        put_number(&mut p, 3, 0);
        put_number(&mut p, 4, 9);
        w.write_all(b"HW\0\0\x01")?;
        w.write_all(&(p.len() as u16).to_be_bytes())?;
        w.write_all(&(self.body.len() as u32).to_be_bytes())?;
        w.write_all(&p)?;
        w.write_all(&self.body)?;
        w.flush()?;
        Ok(())
    }
}
fn tlv(tag: &str, value: &str) -> String {
    format!("{tag:<16}{:<16}{value}", value.len())
}
fn hello(auth: u32, session: u32, key: &[u8], buf: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    put_bytes(&mut out, 1, b"OHOS HDC");
    put_number(&mut out, 2, auth);
    put_number(&mut out, 3, session);
    put_bytes(&mut out, 4, key);
    put_bytes(&mut out, 5, buf);
    put_bytes(&mut out, 6, b"Ver: 3.2.0f");
    out
}
fn handshake(stream: &mut TcpStream, pem: &[u8]) -> Result<()> {
    let first = Packet::read(stream)?;
    ensure!(
        first.command == HANDSHAKE && first.channel == 0,
        "handshake required"
    );
    let f = fields(&first.body)?;
    ensure!(
        bytes(&f, 1)? == b"OHOS HDC" && number(&f, 2)? == 0,
        "invalid initial handshake"
    );
    let session = number(&f, 3)?;
    let key = bytes(&f, 4)?.to_vec();
    ensure!(session != 0 && key.len() <= 128, "invalid session identity");
    let send = |stream: &mut TcpStream, auth, buf: &[u8]| {
        Packet {
            channel: 0,
            command: HANDSHAKE,
            body: hello(auth, session, &key, buf),
        }
        .write(stream)
    };
    send(stream, 3, tlv("authtype", "1").as_bytes())?;
    let public = Packet::read(stream)?;
    ensure!(
        public.command == HANDSHAKE && public.channel == 0,
        "public key handshake required"
    );
    let f = fields(&public.body)?;
    ensure!(
        number(&f, 2)? == 3 && number(&f, 3)? == session,
        "unexpected public key phase"
    );
    let host_key = bytes(&f, 5)?
        .split(|b| *b == 12)
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("missing host public key"))?;
    let normalized = |v: &[u8]| {
        v.iter()
            .copied()
            .filter(|b| !b.is_ascii_whitespace())
            .collect::<Vec<_>>()
    };
    ensure!(
        normalized(host_key) == normalized(pem),
        "host public key is not pre-authorized"
    );
    let token = crate::crypto::hex(&crate::crypto::random::<32>()?);
    send(stream, 2, token.as_bytes())?;
    let signature = Packet::read(stream)?;
    ensure!(
        signature.command == HANDSHAKE && signature.channel == 0,
        "signature handshake required"
    );
    let f = fields(&signature.body)?;
    ensure!(
        number(&f, 2)? == 2 && number(&f, 3)? == session,
        "unexpected signature phase"
    );
    let sig = STANDARD.decode(bytes(&f, 5)?)?;
    ensure!(
        unsafe {
            althdc_hdc_verify(
                pem.as_ptr(),
                pem.len(),
                token.as_ptr(),
                token.len(),
                sig.as_ptr(),
                sig.len(),
            )
        } == 1,
        "host signature rejected"
    );
    let success = tlv("devname", "althdc-harmony-shell") + &tlv("daemonauthstatus", "SUCCESS");
    send(stream, 4, success.as_bytes())
}

fn execute(command: &[u8]) -> Result<Vec<u8>> {
    ensure!(command.len() <= 16384, "shell command too large");
    let command = std::str::from_utf8(command)?.trim_end_matches('\0').trim();
    // The host wraps the full command in double quotes; match ShellCmdTrim.
    let command = command
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(command);
    let parent = unsafe { libc::getpid() };
    let mut process = Command::new("/bin/sh");
    process
        .args(["-c", command])
        .env_clear()
        .env("PATH", "/bin:/system/bin")
        .env("HOME", "/data/local/tmp")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    unsafe {
        process.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0
                || libc::getppid() != parent
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = process.spawn()?;
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
            let mut out = vec![];
            pipe.by_ref()
                .take((MAX_PAYLOAD / 2 + 1) as u64)
                .read_to_end(&mut out)?;
            Ok(out)
        })
    };
    let stdout = read(Box::new(child.stdout.take().unwrap()));
    let stderr = read(Box::new(child.stderr.take().unwrap()));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if stdout.is_finished() && stderr.is_finished() {
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // Keep the leader unreaped until group cleanup so its PID cannot be reused.
    // A shell can spawn descendants which keep stdout open after it exits.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    child.wait()?;
    let mut out = stdout
        .join()
        .map_err(|_| anyhow::anyhow!("stdout reader failed"))??;
    out.extend(
        stderr
            .join()
            .map_err(|_| anyhow::anyhow!("stderr reader failed"))??,
    );
    ensure!(out.len() <= MAX_PAYLOAD, "shell output exceeds limit");
    Ok(out)
}
struct ShellSession {
    child: std::process::Child,
    input: File,
}

fn start_shell(
    writer: &Arc<std::sync::Mutex<TcpStream>>,
    channel: u32,
    root: bool,
) -> Result<ShellSession> {
    let terminal = crate::unix::pty::open()?;
    let input = File::from(terminal.master.try_clone()?);
    let output = File::from(terminal.master);
    let slave = terminal.slave;
    let parent = unsafe { libc::getpid() };
    let mut process = Command::new("/bin/sh");
    process
        .arg("-i")
        .env_clear()
        .env(
            "PATH",
            "/usr/local/bin:/bin:/usr/bin:/system/bin:/vendor/bin",
        )
        .env("HOME", if root { "/root" } else { "/data/local/tmp" })
        .env("TMPDIR", "/data/local/tmp")
        .env("TERM", "ansi")
        .env("USER", if root { "root" } else { "shell" })
        .stdin(std::process::Stdio::from(File::from(slave.try_clone()?)))
        .stdout(std::process::Stdio::from(File::from(slave.try_clone()?)))
        .stderr(std::process::Stdio::from(File::from(slave)));
    unsafe {
        process.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0
                || libc::getppid() != parent
            {
                return Err(std::io::Error::last_os_error());
            }
            if libc::setsid() < 0 || libc::ioctl(0, 0x540E, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = process.spawn()?;
    std::thread::spawn({
        let writer = writer.clone();
        move || {
            let mut output = output;
            let mut buffer = [0u8; 16 * 1024];
            loop {
                match output.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(size) => {
                        if forward::send(
                            &writer,
                            Packet {
                                channel,
                                command: ECHO_RAW,
                                body: buffer[..size].to_vec(),
                            },
                        )
                        .is_err()
                        {
                            break;
                        }
                    }
                }
            }
            let _ = forward::send(
                &writer,
                Packet {
                    channel,
                    command: CLOSE,
                    body: vec![1],
                },
            );
        }
    });
    Ok(ShellSession { child, input })
}

fn stop_shell(shell: &mut ShellSession) {
    let _ = shell.child.kill();
    let _ = shell.child.wait();
}

fn session(mut stream: TcpStream, pem: &[u8], root: bool) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    stream.set_nodelay(true)?;
    handshake(&mut stream, pem)?;
    stream.set_read_timeout(None)?;
    let writer = Arc::new(std::sync::Mutex::new(stream.try_clone()?));
    let mut forwarding = forward::Forwarding::new(writer.clone());
    let mut shell = None;
    loop {
        let p = Packet::read(&mut stream)?;
        match p.command {
            12 => { /* Host announces a task channel before forward setup. */ }
            2501 | 2503 | 2505 | 2506 => {
                forwarding.dispatch(p)?;
            }
            5000 => { /* Optional HDC heartbeat, no service dispatch. */ }
            EXECUTE => {
                let body =
                    execute(&p.body).unwrap_or_else(|e| format!("althdc: {e}\n").into_bytes());
                forward::send(
                    &writer,
                    Packet {
                        channel: p.channel,
                        command: ECHO_RAW,
                        body,
                    },
                )?;
                forward::send(
                    &writer,
                    Packet {
                        channel: p.channel,
                        command: CLOSE,
                        body: vec![1],
                    },
                )?;
            }
            SHELL_INIT => {
                ensure!(shell.is_none(), "HDC shell already initialized");
                shell = Some(start_shell(&writer, p.channel, root)?);
            }
            SHELL_DATA => {
                let shell = shell
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!("HDC shell is not initialized"))?;
                shell.input.write_all(&p.body)?;
                shell.input.flush()?;
            }
            CLOSE => {
                if shell.is_some() {
                    if p.body.first().is_some_and(|b| *b > 0) {
                        if let Some(shell) = shell.as_mut() {
                            stop_shell(shell);
                        }
                    }
                    shell = None;
                }
                forwarding.close_channel(p.channel);
                if p.body.first().is_some_and(|b| *b > 0) {
                    forward::send(
                        &writer,
                        Packet {
                            channel: p.channel,
                            command: CLOSE,
                            body: vec![p.body[0] - 1],
                        },
                    )?;
                }
            }
            _ => {
                eprintln!(
                    "unsupported HDC command {} on channel {}",
                    p.command, p.channel
                );
                forward::send(
                    &writer,
                    Packet {
                        channel: p.channel,
                        command: 9,
                        body: b"\0Unsupported command in this HDC backend\0".to_vec(),
                    },
                )?;
                forward::send(
                    &writer,
                    Packet {
                        channel: p.channel,
                        command: CLOSE,
                        body: vec![1],
                    },
                )?;
            }
        }
    }
}

/// Run an HDC listener after loading its pinned key.
///
/// Root mode is an explicit deployment choice. The default keeps the network
/// HDC process and its command shells at the normal shell identity.
pub fn run(addr: SocketAddr, key_path: &str, root: bool) -> Result<()> {
    ensure!(
        crate::unix::ksu::standalone(),
        "HDC backend requires native OHOS build"
    );
    ensure!(
        unsafe { libc::geteuid() } == 0,
        "startup requires root to drop privileges"
    );
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(key_path)?;
    let info = file.metadata()?;
    ensure!(
        info.is_file() && info.uid() == 0 && info.mode() & 0o022 == 0 && info.len() <= 4096,
        "unsafe authorized-key file"
    );
    let mut pem = vec![];
    file.read_to_end(&mut pem)?;
    ensure!(
        pem.starts_with(b"-----BEGIN PUBLIC KEY-----"),
        "expected PEM public key"
    );
    let listener = if addr.ip().is_loopback() {
        TcpListener::bind(addr)?
    } else {
        let endpoints = crate::unix::network::discover(&["wt0".into()], false)?;
        let ep = endpoints
            .into_iter()
            .find(|ep| std::net::IpAddr::V4(ep.address) == addr.ip())
            .ok_or_else(|| {
                anyhow::anyhow!("HDC must bind loopback or an existing NetBird wt0 address")
            })?;
        // Bind and enforce ingress on the encrypted overlay, not merely its IP.
        let (_, mut listeners) = crate::unix::network::listeners(&[ep], addr.port(), false)?;
        let listener = listeners.remove(0);
        listener.set_nonblocking(false)?;
        listener
    };
    if !root {
        crate::unix::ksu::restrict_network(false)?;
    }
    if let Ok(parent) = std::env::var("HSVC_PARENT_PID") {
        let parent: libc::pid_t = parent.parse()?;
        ensure!(
            parent > 1
                && unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM, 0, 0, 0) } == 0
                && unsafe { libc::getppid() } == parent,
            "HDC supervisor exited"
        );
    }
    eprintln!(
        "HDC {} backend listening at {} as uid {}",
        if root { "root" } else { "shell" },
        listener.local_addr()?,
        unsafe { libc::geteuid() }
    );
    let count = Arc::new(AtomicUsize::new(0));
    let pem = Arc::new(pem);
    for stream in listener.incoming() {
        let stream = stream?;
        if count.fetch_add(1, Ordering::AcqRel) >= 8 {
            count.fetch_sub(1, Ordering::AcqRel);
            drop(stream);
            continue;
        }
        let count = count.clone();
        let pem = pem.clone();
        std::thread::spawn(move || {
            if let Err(e) = session(stream, &pem, root) {
                eprintln!("HDC session closed: {e}");
            }
            count.fetch_sub(1, Ordering::AcqRel);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packet_round_trip() {
        let p = Packet {
            channel: 7,
            command: EXECUTE,
            body: b"id".to_vec(),
        };
        let mut b = vec![];
        p.write(&mut b).unwrap();
        assert_eq!(Packet::read(&mut &b[..]).unwrap(), p);
    }
    #[test]
    fn rejects_oversized_frame() {
        let b = b"HW\0\0\x01\0\x08\x7f\xff\xff\xff";
        assert!(Packet::read(&mut &b[..]).is_err());
    }
    #[test]
    fn rejects_varint_overflow() {
        assert!(varint(&mut &[255u8; 10][..]).is_err());
    }
    #[test]
    fn rejects_duplicate_fields() {
        assert!(fields(&[8, 1, 8, 2]).is_err());
    }
    #[test]
    fn rejects_commands_before_authentication() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handler = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handshake(&mut stream, b"not-a-key").is_err()
        });
        let mut stream = TcpStream::connect(address).unwrap();
        Packet {
            channel: 1,
            command: EXECUTE,
            body: b"id".to_vec(),
        }
        .write(&mut stream)
        .unwrap();
        assert!(handler.join().unwrap());
    }
    #[test]
    fn rejects_unpinned_public_key() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handler = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handshake(&mut stream, b"trusted-key")
                .unwrap_err()
                .to_string()
        });
        let mut stream = TcpStream::connect(address).unwrap();
        Packet {
            channel: 0,
            command: HANDSHAKE,
            body: hello(0, 42, b"test", b""),
        }
        .write(&mut stream)
        .unwrap();
        assert_eq!(Packet::read(&mut stream).unwrap().command, HANDSHAKE);
        Packet {
            channel: 0,
            command: HANDSHAKE,
            body: hello(3, 42, b"test", b"host\x0cother-key"),
        }
        .write(&mut stream)
        .unwrap();
        assert!(handler.join().unwrap().contains("not pre-authorized"));
    }
}
