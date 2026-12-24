//! Runs inside the loopback-only worker namespace. Only the test build
//! accepts a pre-connected socket from the native integration harness.
#[path = "codex/config.rs"]
mod config;
use config::{Launch, VERSION, codex};
use std::{
    env, fs,
    io::{self, Read},
    net::{Ipv4Addr, Shutdown, SocketAddrV4, TcpListener},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use zentrale_worker::{ready, serve, tunnel, until, watch};

fn check_network() -> io::Result<()> {
    let mut list = std::ptr::null_mut();
    // SAFETY: getifaddrs supplies a linked list valid up to freeifaddrs.
    let isolated = unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut current = list;
        let mut loopbacks = 0;
        let mut ok = true;
        while let Some(entry) = current.as_ref() {
            let flags = entry.ifa_flags as i32;
            ok &= flags & libc::IFF_LOOPBACK != 0 && flags & libc::IFF_UP != 0;
            if entry
                .ifa_addr
                .as_ref()
                .is_some_and(|a| a.sa_family as i32 == libc::AF_PACKET)
            {
                loopbacks += 1;
            }
            current = entry.ifa_next;
        }
        libc::freeifaddrs(list);
        ok && loopbacks == 1
    };
    if isolated {
        Ok(())
    } else {
        Err(io::Error::other(
            "Codex worker requires a network namespace with only loopback",
        ))
    }
}

fn check_version() -> io::Result<()> {
    let out = codex().arg("--version").output()?;
    if !out.status.success() || out.stdout.trim_ascii() != format!("codex-cli {VERSION}").as_bytes()
    {
        return Err(io::Error::other(format!(
            "Zentrale requires codex-cli {VERSION}"
        )));
    }
    Ok(())
}

fn relay(path: &str) -> io::Result<()> {
    for name in ["ZENTRALE_CODEX_PROVIDER_KEY", "ZENTRALE_CODEX_MCP_KEY"] {
        if env::var_os(name).is_some_and(|s| !s.is_empty()) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }

    fn copy(mut from: impl Read, mut to: impl io::Write) -> io::Result<()> {
        let mut buf = [0; 16384];
        loop {
            let n = from.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            to.write_all(&buf[..n])?;
            to.flush()?;
        }
    }
    let stream = UnixStream::connect(path)?;
    let input = stream.try_clone()?;
    thread::spawn(move || {
        let _ = copy(io::stdin().lock(), &input);
        let _ = input.shutdown(Shutdown::Write);
    });
    copy(stream, io::stdout().lock())
}

fn main() -> io::Result<()> {
    // SAFETY: set once at startup, before any threads are created.
    unsafe {
        libc::umask(0o077);
    }
    let path = env::var("ZENTRALE_CODEX_SOCKET").unwrap_or_default();
    match &env::args().skip(1).collect::<Vec<_>>()[..] {
        [cmd] if cmd == "health" => return UnixStream::connect(path).map(drop),
        [cmd, path] if cmd == "codex-exec-relay" => return relay(path),
        #[cfg(feature = "fixture")]
        [cmd] if cmd == "fixture" => {
            check_version()?;
            // SAFETY: fd 3 is the connected socket passed via ExtraFiles.
            let socket = unsafe { UnixStream::from_raw_fd(3) };
            let copy = socket.try_clone()?;
            drop(socket);
            return launch(copy, None);
        }
        [] => (),
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    }
    check_network()?;
    check_version()?;
    let socket = Path::new(&path);
    let root = socket
        .parent()
        .and_then(Path::to_str)
        .filter(|_| socket.is_absolute())
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_owned();
    serve(socket, 0o600, move |client| {
        let root = root.clone();
        thread::spawn(move || {
            if let Err(e) = check_network().and_then(|_| launch(client, Some(&root)))
                && e.kind() != io::ErrorKind::UnexpectedEof
            {
                eprintln!("Codex worker session failed: {e}");
            }
        });
    })
}

struct Scratch(String);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Scratch {
    fn new(private: bool) -> io::Result<Self> {
        let root = env::temp_dir();
        if private {
            let swap_off = fs::read_to_string("/proc/swaps")
                .is_ok_and(|s| s.starts_with("Filename") && s.trim().lines().count() == 1)
                || fs::read_to_string("/sys/fs/cgroup/memory.swap.max")
                    .is_ok_and(|s| s.trim() == "0");
            let fd = fs::File::open(&root)?;
            let mut stat = std::mem::MaybeUninit::uninit();
            // SAFETY: fstatfs initializes stat on success, fd is held open.
            let tmpfs = unsafe {
                libc::fstatfs(fd.as_raw_fd(), stat.as_mut_ptr()) == 0
                    && stat.assume_init().f_type as u64 == 0x01021994
            };
            if !root.is_absolute() || !swap_off || !tmpfs {
                return Err(io::Error::other(
                    "private chats require tmpfs and disabled swap",
                ));
            }
        }
        let mut path = format!(
            "{}/session-XXXXXX\0",
            root.to_str().ok_or(io::ErrorKind::InvalidData)?
        )
        .into_bytes();
        // SAFETY: mkdtemp replaces only the trailing six X bytes before NUL.
        if unsafe { libc::mkdtemp(path.as_mut_ptr().cast()) }.is_null() {
            return Err(io::Error::last_os_error());
        }
        path.pop();
        Ok(Self(String::from_utf8(path).unwrap()))
    }
}

// One fixed destination per session. Dropping the owner wakes both the
// listener and every outstanding HTTP, streaming or WebSocket exchange.
fn forward(address: String) -> io::Result<(SocketAddrV4, UnixStream)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let endpoint = SocketAddrV4::new(Ipv4Addr::LOCALHOST, listener.local_addr()?.port());
    listener.set_nonblocking(true)?;
    let (owner, cancel) = UnixStream::pair()?;
    thread::spawn(move || {
        let cancel = Arc::new(cancel);
        let mut fds = [
            watch(listener.as_raw_fd(), libc::POLLIN),
            watch(cancel.as_raw_fd(), libc::POLLIN),
        ];
        while ready(&mut fds, None).is_ok() && fds[1].revents == 0 {
            let Ok((tcp, _)) = listener.accept() else {
                continue;
            };
            let cancel = cancel.clone();
            let address = address.clone();
            thread::spawn(move || {
                if let Ok(unix) = UnixStream::connect(address) {
                    let _ = tcp.set_nodelay(true);
                    let _ = tunnel(unix, tcp, Some(&cancel), None);
                }
            });
        }
    });
    Ok((endpoint, owner))
}

fn read_launch(mut client: &UnixStream) -> io::Result<Launch> {
    // Consume exactly the header. Later bytes are already JSON-RPC for
    // Codex, which inherits the same socket as stdin.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut buf = Vec::new();
    let mut peek = [0u8; 4096];
    while buf.len() < 65536 {
        client.set_read_timeout(Some(until(deadline)?))?;
        // SAFETY: recv can only write into the given local byte array.
        let n = unsafe {
            libc::recv(
                client.as_raw_fd(),
                peek.as_mut_ptr().cast(),
                peek.len(),
                libc::MSG_PEEK,
            )
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let end = peek[..n as usize].iter().position(|&b| b == b'\n');
        let start = buf.len();
        let size = start + end.map_or(n as usize, |i| i + 1);
        if size > 65536 {
            break;
        }
        buf.resize(size, 0);
        client.read_exact(&mut buf[start..])?;
        if end.is_some() {
            client.set_read_timeout(None)?;
            return serde_json::from_slice(&buf).map_err(|_| io::ErrorKind::InvalidData.into());
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}

fn launch(client: UnixStream, root: Option<&str>) -> io::Result<()> {
    let mut spec = read_launch(&client)?;
    if let Some(root) = root {
        spec.validate(root)?;
    }
    let _scratch = if spec.side && spec.directory.is_empty() {
        let dir = Scratch::new(spec.temporary)?;
        spec.directory.clone_from(&dir.0);
        Some(dir)
    } else {
        None
    };
    let bridge = if spec.history_only {
        None
    } else {
        Some(forward(std::mem::take(&mut spec.bridge))?)
    };
    let mut command = spec.command(bridge.as_ref().map(|b| b.0))?;
    run(&client, &mut command, spec.temporary)
}

fn run(client: &UnixStream, command: &mut Command, private: bool) -> io::Result<()> {
    let input = OwnedFd::from(client.try_clone()?);
    let output = OwnedFd::from(client.try_clone()?);
    command.stdin(input).stdout(output).stderr(Stdio::null());
    // SAFETY: the only operation between fork and exec is a prctl syscall.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    let wait = || -> io::Result<()> {
        // SAFETY: pidfd_open returns a new owned descriptor or -1.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let pid = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        let mut fds = [
            watch(pid.as_raw_fd(), libc::POLLIN),
            watch(client.as_raw_fd(), libc::POLLRDHUP),
        ];
        ready(&mut fds, None)?;
        if fds[0].revents == 0 {
            // A regular thread gets a bounded window to flush its store.
            if private {
                return Err(io::ErrorKind::TimedOut.into());
            }
            ready(&mut fds[..1], Some(Instant::now() + Duration::from_secs(5)))?;
        }
        Ok(())
    }();
    if wait.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    match wait {
        Err(err) if err.kind() == io::ErrorKind::TimedOut => Ok(()),
        Ok(()) if !status.success() => Err(io::Error::other(format!("Codex exited with {status}"))),
        result => result,
    }
}

#[cfg(test)]
#[path = "codex/tests.rs"]
mod tests;
