//! Transparent, bounded host-to-container ADB relay. No ADB authentication is
//! terminated here; the container's adbd authenticates the computer itself.
use altdb::unix::{ksu, network};
use anyhow::{Result, ensure};
use std::{
    fs::File,
    io,
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{fs::MetadataExt, process::CommandExt},
    },
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

fn main() {
    if let Err(e) = run() {
        eprintln!("anco-adb-relay: {e}");
        std::process::exit(1);
    }
}

fn listener(addr: SocketAddr) -> Result<TcpListener> {
    if addr.ip().is_loopback() {
        return Ok(TcpListener::bind(addr)?);
    }
    let endpoints = network::discover(&["wt0".into()], false)?;
    let endpoint = endpoints
        .into_iter()
        .find(|ep| std::net::IpAddr::V4(ep.address) == addr.ip())
        .ok_or_else(|| anyhow::anyhow!("relay must bind loopback or the NetBird wt0 address"))?;
    let (_, mut sockets) = network::listeners(&[endpoint], addr.port(), false)?;
    let socket = sockets.remove(0);
    socket.set_nonblocking(false)?;
    Ok(socket)
}

fn worker(target: SocketAddr) -> Result<()> {
    // setns is performed in the root parent's pre_exec. The worker gives up
    // root before parsing or forwarding any bytes from the accepted socket.
    let parent = unsafe { libc::getppid() };
    ksu::restrict_network(false)?;
    // Credential changes clear PDEATHSIG; re-arm after dropping root.
    ensure!(
        unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) } == 0,
        "cannot arm worker parent-death signal"
    );
    ensure!(
        parent > 1 && unsafe { libc::getppid() } == parent,
        "relay parent exited"
    );
    ensure!(
        target.ip().is_loopback(),
        "container target must be loopback"
    );
    let incoming = unsafe { TcpStream::from_raw_fd(3) };
    let upstream = TcpStream::connect_timeout(&target, Duration::from_secs(5))?;
    incoming.set_nodelay(true)?;
    upstream.set_nodelay(true)?;
    let mut a = incoming.try_clone()?;
    let mut b = upstream.try_clone()?;
    let upload = std::thread::spawn(move || {
        let result = io::copy(&mut a, &mut b);
        let _ = b.shutdown(Shutdown::Write);
        if result.is_err() {
            let _ = a.shutdown(Shutdown::Both);
            let _ = b.shutdown(Shutdown::Both);
        }
        result
    });
    let mut a = incoming;
    let mut b = upstream;
    let downloaded = io::copy(&mut b, &mut a);
    let _ = a.shutdown(Shutdown::Both);
    let _ = b.shutdown(Shutdown::Both);
    let uploaded = upload
        .join()
        .map_err(|_| anyhow::anyhow!("upload thread failed"))?;
    downloaded?;
    uploaded?;
    Ok(())
}

fn namespace(pid: u32) -> Result<File> {
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline"))?;
    ensure!(
        container_command(&cmdline),
        "target PID must be container zygote/adbd"
    );
    let path = format!("/proc/{pid}/ns/net");
    ensure!(
        std::fs::read_link(&path)? != std::fs::read_link("/proc/1/ns/net")?,
        "target has host network namespace"
    );
    Ok(File::open(path)?)
}

fn container_command(cmdline: &[u8]) -> bool {
    let Ok(name) = std::str::from_utf8(cmdline.split(|b| *b == 0).next().unwrap_or_default())
    else {
        return false;
    };
    matches!(
        name.rsplit('/').next().unwrap_or_default(),
        "zygote64" | "zygote" | "adbd"
    )
}

fn namespace_identity(file: &File) -> Result<(u64, u64)> {
    let info = file.metadata()?;
    Ok((info.dev(), info.ino()))
}

fn verify_namespace(pid: u32, original: (u64, u64)) -> Result<File> {
    let file = namespace(pid)?;
    ensure!(
        namespace_identity(&file)? == original,
        "container network namespace changed; restart relay to rediscover it"
    );
    Ok(file)
}

fn ready(socket: &TcpListener) -> Result<bool> {
    let mut descriptor = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let count = unsafe { libc::poll(&mut descriptor, 1, 1000) };
    if count < 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(error.into());
    }
    ensure!(
        descriptor.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) == 0,
        "relay listener failed"
    );
    Ok(descriptor.revents & libc::POLLIN != 0)
}

fn run() -> Result<()> {
    ensure!(ksu::standalone(), "relay requires a native OHOS build");
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() == 2 && args[0] == "--worker" {
        return worker(args[1].parse()?);
    }
    ensure!(
        args.len() == 3,
        "usage: anco-adb-relay CONTAINER_PID LISTEN_IP:PORT CONTAINER_PORT"
    );
    ensure!(
        unsafe { libc::geteuid() } == 0,
        "relay startup requires root for setns"
    );
    let pid: u32 = args[0].parse()?;
    let address: SocketAddr = args[1].parse()?;
    let port: u16 = args[2].parse()?;
    ensure!(address.port() >= 1024 && port != 0, "invalid relay port");
    let original = namespace_identity(&namespace(pid)?)?;
    let socket = listener(address)?;
    socket.set_nonblocking(true)?;
    let target = SocketAddr::from(([127, 0, 0, 1], port));
    eprintln!(
        "container ADB relay {} -> container PID {pid}, {target}",
        socket.local_addr()?
    );
    let active = Arc::new(AtomicUsize::new(0));
    loop {
        // Observe namespace lifecycle only. Never write freezer state or wake
        // the Android container. Exit on replacement so hsvc rediscovers it.
        let _ = verify_namespace(pid, original)?;
        if !ready(&socket)? {
            continue;
        }
        let incoming = match socket.accept() {
            Ok((incoming, _)) => incoming,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
            Err(error) => return Err(error.into()),
        };
        let ns = verify_namespace(pid, original)?;
        if active.fetch_add(1, Ordering::AcqRel) >= 16 {
            active.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        let fd = incoming.as_raw_fd();
        let nsfd = ns.as_raw_fd();
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args(["--worker", &target.to_string()])
            .env_clear()
            .env("PATH", "/bin:/system/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        unsafe {
            command.pre_exec(move || {
                if libc::setns(nsfd, libc::CLONE_NEWNET) < 0
                    || libc::dup2(fd, 3) < 0
                    || libc::fcntl(3, libc::F_SETFD, 0) < 0
                    || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0
                    || libc::getppid() == 1
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                active.fetch_sub(1, Ordering::AcqRel);
                eprintln!("relay worker spawn failed: {e}");
                continue;
            }
        };
        let active = active.clone();
        std::thread::spawn(move || {
            match child.wait() {
                Ok(status) if status.success() => {}
                Ok(status) => eprintln!("relay worker exited: {status}"),
                Err(e) => eprintln!("relay worker wait failed: {e}"),
            }
            active.fetch_sub(1, Ordering::AcqRel);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_identity_uses_argv_not_comm() {
        assert!(container_command(b"zygote64\0\0\0"));
        assert!(container_command(
            b"/apex/com.android.adbd/bin/adbd\0--root_seclabel=test\0"
        ));
        assert!(!container_command(b"main\0"));
        assert!(!container_command(b"sh\0-c\0zygote64"));
        assert!(!container_command(b"zygote64-malicious\0"));
        assert!(!container_command(b"\xff\0"));
    }
    #[test]
    fn listener_is_loopback_and_poll_is_passive() {
        let socket = listener("127.0.0.1:0".parse().unwrap()).unwrap();
        assert!(socket.local_addr().unwrap().ip().is_loopback());
        let _client = TcpStream::connect(socket.local_addr().unwrap()).unwrap();
        assert!(ready(&socket).unwrap());
    }
    #[test]
    fn rejects_non_overlay_listener() {
        assert!(listener("0.0.0.0:5556".parse().unwrap()).is_err());
    }
}
