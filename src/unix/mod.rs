pub mod daemon;
mod environment;
pub mod ipc;
pub mod ksu;
pub mod mdns;
pub mod network;
pub mod pty;
pub mod services;
pub mod socket;
pub mod store;
pub mod transport;
pub mod worker;

use anyhow::Result;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

pub fn duplicate(fd: RawFd) -> Result<OwnedFd> {
    let n = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if n < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(n) })
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn nonblocking(fd: &impl AsRawFd) -> Result<()> {
    let n = fd.as_raw_fd();
    let flags = unsafe { libc::fcntl(n, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(n, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

/// Non-blocking, close-on-exec `(read, write)` pair that turns an event in
/// another thread or a signal handler into a descriptor poll can wait for.
pub fn wake_pipe() -> Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    nonblocking(&read)?;
    nonblocking(&write)?;
    Ok((read, write))
}

/// poll(2) timeout in milliseconds that covers the earliest deadline, or -1
/// when nothing is pending. Idle loops sleep until an event instead of
/// waking on a fixed interval and re-checking unchanged state.
pub fn poll_timeout(deadlines: impl IntoIterator<Item = std::time::Instant>) -> libc::c_int {
    let Some(next) = deadlines.into_iter().min() else {
        return -1;
    };
    let remaining = next.saturating_duration_since(std::time::Instant::now());
    // Round up so sub-millisecond truncation cannot poll a not-yet-expired
    // deadline again with a zero timeout.
    let millis = remaining.as_millis().saturating_add(1);
    i32::try_from(millis).unwrap_or(i32::MAX - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn poll_timeout_covers_the_earliest_deadline() {
        assert_eq!(poll_timeout([]), -1);
        assert_eq!(poll_timeout([Instant::now() - Duration::from_secs(1)]), 1);
        let soon = poll_timeout([
            Instant::now() + Duration::from_secs(60),
            Instant::now() + Duration::from_millis(250),
        ]);
        assert!((250..=252).contains(&soon), "unexpected timeout {soon}");
        assert_eq!(
            poll_timeout([Instant::now() + Duration::from_secs(3600 * 24 * 400)]),
            i32::MAX - 1
        );
    }

    #[test]
    fn wake_pipe_is_pollable_until_drained() {
        let (read, write) = wake_pipe().unwrap();
        let mut pfd = libc::pollfd {
            fd: read.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        unsafe { libc::poll(&mut pfd, 1, 0) };
        assert_eq!(pfd.revents, 0, "a fresh pipe is not readable");
        unsafe { libc::write(write.as_raw_fd(), b"x".as_ptr().cast(), 1) };
        unsafe { libc::poll(&mut pfd, 1, 0) };
        assert_ne!(
            pfd.revents & libc::POLLIN,
            0,
            "a signalled pipe is readable"
        );
        let mut byte = [0u8; 8];
        let n = unsafe { libc::read(read.as_raw_fd(), byte.as_mut_ptr().cast(), byte.len()) };
        assert_eq!(n, 1, "the read end is non-blocking and delivers the byte");
        unsafe { libc::poll(&mut pfd, 1, 0) };
        assert_eq!(pfd.revents, 0, "a drained pipe is not readable");
        for fd in [&read, &write] {
            let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
            assert_ne!(
                flags & libc::FD_CLOEXEC,
                0,
                "children must not inherit the pipe"
            );
        }
    }
}
