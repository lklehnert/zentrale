//! Isolated Goose profiles and the direct sharing transport.
pub mod egress;
pub mod goose;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    os::{
        fd::{AsRawFd, RawFd},
        unix::{
            fs::{FileTypeExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::Path,
    time::{Duration, Instant},
};

/// A private process must never page conversation content to disk.
pub fn swap_disabled() -> bool {
    fs::read_to_string("/proc/swaps")
        .is_ok_and(|s| s.starts_with("Filename") && s.trim().lines().count() == 1)
        || fs::read_to_string("/sys/fs/cgroup/memory.swap.max").is_ok_and(|s| s.trim() == "0")
}

pub fn is_tmpfs(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut buffer = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the live descriptor and writable buffer have the required types.
    unsafe {
        libc::fstatfs(file.as_raw_fd(), buffer.as_mut_ptr()) == 0
            && i128::from(buffer.assume_init().f_type) == i128::from(libc::TMPFS_MAGIC)
    }
}

pub fn serve(path: &Path, mode: u32, accept: impl Fn(UnixStream)) -> io::Result<()> {
    let dir = File::open(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    dir.try_lock()?;
    if fs::symlink_metadata(path).is_ok_and(|s| s.file_type().is_socket()) {
        fs::remove_file(path)?;
    }
    let socket = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    for stream in socket.incoming() {
        accept(stream?);
    }
    Ok(())
}

pub fn until(deadline: Instant) -> io::Result<Duration> {
    let duration = deadline.saturating_duration_since(Instant::now());
    if duration.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(duration)
}

pub fn watch(fd: RawFd, events: i16) -> libc::pollfd {
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}

pub fn ready(fds: &mut [libc::pollfd], deadline: Option<Instant>) -> io::Result<()> {
    loop {
        let ms = match deadline {
            None => -1,
            Some(d) => until(d)?.as_millis().clamp(1, i32::MAX as u128) as i32,
        };
        // SAFETY: this slice is valid and exclusively borrowed throughout poll.
        match unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, ms) } {
            0 => return Err(io::ErrorKind::TimedOut.into()),
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => continue,
            -1 => return Err(io::Error::last_os_error()),
            _ => return Ok(()),
        }
    }
}

// One bounded buffer per direction. A stalled upload must not block a
// response or prevent cancellation when the owning session disappears.
#[derive(Default)]
struct Flow {
    buffered: Vec<u8>,
    sent: usize,
    eof: bool,
}
impl Flow {
    fn events(&self) -> (i16, i16) {
        if self.eof {
            (0, 0)
        } else if self.sent == self.buffered.len() {
            (libc::POLLIN, 0)
        } else {
            (0, libc::POLLOUT)
        }
    }
    fn forward(&mut self, from: &mut impl Read, to: &mut impl Write) -> io::Result<bool> {
        if self.eof {
            return Ok(false);
        }
        if self.sent == self.buffered.len() {
            self.buffered.resize(32768, 0);
            let result = from.read(&mut self.buffered);
            self.sent = 0;
            self.buffered
                .truncate(result.as_ref().copied().unwrap_or(0));
            match result {
                Ok(0) => {
                    self.eof = true;
                    return Ok(true);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(e) => return Err(e),
                _ => {}
            }
        }
        match to.write(&self.buffered[self.sent..]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => self.sent += n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(e) => return Err(e),
        }
        Ok(false)
    }
}

pub fn tunnel(
    mut unix: UnixStream,
    mut tcp: TcpStream,
    cancel: Option<&UnixStream>,
    deadline: Option<Instant>,
) -> io::Result<()> {
    unix.set_nonblocking(true)?;
    tcp.set_nonblocking(true)?;
    let (mut outgoing, mut incoming) = (Flow::default(), Flow::default());
    while !outgoing.eof || !incoming.eof {
        let (ur, tw) = outgoing.events();
        let (tr, uw) = incoming.events();
        let mut fds = [
            watch(if ur | uw == 0 { -1 } else { unix.as_raw_fd() }, ur | uw),
            watch(if tr | tw == 0 { -1 } else { tcp.as_raw_fd() }, tr | tw),
            watch(cancel.map_or(-1, AsRawFd::as_raw_fd), libc::POLLIN),
        ];
        ready(&mut fds, deadline)?;
        if fds[2].revents != 0 {
            break;
        }
        if outgoing.forward(&mut unix, &mut tcp)? {
            tcp.shutdown(Shutdown::Write)?;
            // A closed provider socket ends the HTTP exchange. A direct
            // client may still be waiting for its reply after half-close.
            if cancel.is_some() {
                break;
            }
        }
        if incoming.forward(&mut tcp, &mut unix)? {
            unix.shutdown(Shutdown::Write)?;
            if cancel.is_none() {
                break;
            }
        }
    }
    Ok(())
}
