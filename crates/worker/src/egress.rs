//! Per-process egress for Linux helpers. The kernel applies the same filter
//! after fork and exec. Never inspect a child's mutable sockaddr or let the
//! child briefly own an unbound internet socket.
use std::{
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::Command,
};

#[derive(Clone, Copy)]
pub enum Egress {
    Bridge,
    WireGuard,
    UnixOnly,
    Offline,
    LinkInfo,
}

impl Egress {
    pub fn enforce(self, cmd: &mut Command) -> io::Result<()> {
        let local = !matches!(self, Self::Bridge | Self::WireGuard);
        let sender = if local {
            None
        } else {
            let (sender, receiver) = UnixStream::pair()?;
            std::thread::Builder::new()
                .name("socket-policy".into())
                .spawn(move || {
                    if let Ok(Some(fd)) = transfer(&receiver, None) {
                        drop(receiver);
                        self.serve(fd);
                    }
                })?;
            Some(sender)
        };
        // SAFETY: the post-fork closure uses only stack storage and raw
        // syscalls. The notification socket is close-on-exec.
        unsafe {
            cmd.pre_exec(move || {
                let mut filter = rules(self, local);
                let program = libc::sock_fprog {
                    len: filter.len() as u16,
                    filter: filter.as_mut_ptr(),
                };
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                let flags = if local {
                    0
                } else {
                    libc::SECCOMP_FILTER_FLAG_NEW_LISTENER
                };
                let fd = libc::syscall(
                    libc::SYS_seccomp,
                    libc::SECCOMP_SET_MODE_FILTER,
                    flags,
                    &program,
                );
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                if let Some(sock) = &sender {
                    let listener = OwnedFd::from_raw_fd(fd as RawFd);
                    transfer(sock, Some(listener.as_raw_fd()))?;
                }
                Ok(())
            });
        }
        Ok(())
    }

    fn serve(self, listener: OwnedFd) {
        let fd = listener.as_raw_fd();
        let mut poll = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            // SAFETY: poll and ioctl use their corresponding Linux ABI
            // structures, owned by this thread for the entire call.
            unsafe {
                if libc::poll(&mut poll, 1, -1) < 0 {
                    if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }
                if poll.revents & libc::POLLIN == 0 {
                    break;
                }
                let mut req: libc::seccomp_notif = std::mem::zeroed();
                if libc::ioctl(fd, libc::SECCOMP_IOCTL_NOTIF_RECV, &mut req) < 0 {
                    if matches!(
                        io::Error::last_os_error().raw_os_error(),
                        Some(libc::ENOENT | libc::EINTR)
                    ) {
                        continue;
                    }
                    break;
                }
                if self.supply(fd, &req) {
                    continue;
                }
                let deny = libc::seccomp_notif_resp {
                    id: req.id,
                    val: 0,
                    error: -libc::EPERM,
                    flags: 0,
                };
                libc::ioctl(fd, libc::SECCOMP_IOCTL_NOTIF_SEND, &deny);
            }
        }
    }

    fn supply(self, listener: RawFd, req: &libc::seccomp_notif) -> bool {
        let [domain, kind, protocol, ..] = req.data.args.map(|n| n as i32);
        if !matches!(domain, libc::AF_INET | libc::AF_INET6)
            || kind & !(libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC) != libc::SOCK_STREAM
            || !matches!(protocol, 0 | libc::IPPROTO_TCP)
        {
            return false;
        }
        let device = match self {
            Self::Bridge => c"lo",
            Self::WireGuard => c"wg0",
            _ => return false,
        };
        // SAFETY: only successful socket calls create an owned fd. ADDFD
        // atomically duplicates it into the requester and completes the
        // syscall. A cancelled request never receives the descriptor.
        unsafe {
            let fd = libc::socket(domain, kind | libc::SOCK_CLOEXEC, protocol);
            if fd < 0 {
                return false;
            }
            let socket = OwnedFd::from_raw_fd(fd);
            if libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_BINDTODEVICE,
                device.as_ptr().cast(),
                device.count_bytes() as u32 + 1,
            ) < 0
            {
                return false;
            }
            let add = libc::seccomp_notif_addfd {
                id: req.id,
                flags: libc::SECCOMP_ADDFD_FLAG_SEND as u32,
                srcfd: socket.as_raw_fd() as u32,
                newfd: 0,
                newfd_flags: (kind & libc::SOCK_CLOEXEC) as u32,
            };
            libc::ioctl(listener, libc::SECCOMP_IOCTL_NOTIF_ADDFD, &add) >= 0
        }
    }
}

// One private socketpair carries one descriptor from the pre-exec child.
// Both ends are closed on exec, so the helper never sees the control path.
fn transfer(sock: &UnixStream, send: Option<RawFd>) -> io::Result<Option<OwnedFd>> {
    // SAFETY: aligned ancillary space for exactly one fd on supported
    // 64-bit Linux targets. The kernel writes the received fd via recvmsg.
    unsafe {
        let mut control = [0usize; 3];
        let mut byte = 0u8;
        let mut iov = libc::iovec {
            iov_base: std::ptr::addr_of_mut!(byte).cast(),
            iov_len: 1,
        };
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = size_of_val(&control) as _;
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        let header = libc::CMSG_FIRSTHDR(&msg);
        let size = libc::CMSG_LEN(size_of::<RawFd>() as u32) as _;
        let data = libc::CMSG_DATA(header).cast::<RawFd>();
        if let Some(fd) = send {
            (*header).cmsg_len = size;
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            data.write(fd);
            if libc::sendmsg(sock.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) != 1 {
                return Err(io::Error::last_os_error());
            }
            return Ok(None);
        }
        if libc::recvmsg(sock.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) != 1
            || (*header).cmsg_len != size
            || (*header).cmsg_level != libc::SOL_SOCKET
            || (*header).cmsg_type != libc::SCM_RIGHTS
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Some(OwnedFd::from_raw_fd(data.read())))
    }
}

// Linux seccomp_data offsets are syscall 0, arch 4, args 16, 24, 32...
fn rules(policy: Egress, local: bool) -> [libc::sock_filter; 21] {
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc00000b7;
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000003e;
    let load = |k| libc::sock_filter {
        code: 0x20,
        jt: 0,
        jf: 0,
        k,
    };
    let eq = |k, jt, jf| libc::sock_filter {
        code: 0x15,
        jt,
        jf,
        k,
    };
    let ret = |k| libc::sock_filter {
        code: 0x06,
        jt: 0,
        jf: 0,
        k,
    };
    let deny = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
    [
        load(4),
        eq(ARCH, 1, 0),
        ret(libc::SECCOMP_RET_KILL_PROCESS),
        load(0),
        libc::sock_filter {
            code: 0x45,
            jt: 0,
            jf: 1,
            k: 0x40000000,
        },
        ret(deny), // x32
        eq(libc::SYS_io_uring_setup as u32, 0, 1),
        ret(deny),
        eq(libc::SYS_socket as u32, 0, 4),
        load(16),
        eq(
            if matches!(policy, Egress::LinkInfo) {
                libc::AF_NETLINK
            } else {
                libc::AF_UNIX
            } as u32,
            0,
            1,
        ),
        ret(if matches!(policy, Egress::UnixOnly | Egress::LinkInfo) {
            libc::SECCOMP_RET_ALLOW
        } else {
            deny
        }),
        ret(if local {
            deny
        } else {
            libc::SECCOMP_RET_USER_NOTIF
        }),
        eq(libc::SYS_setsockopt as u32, 0, 6),
        load(24),
        eq(libc::SOL_SOCKET as u32, 0, 4),
        load(32),
        eq(libc::SO_BINDTODEVICE as u32, 1, 0),
        eq(libc::SO_BINDTOIFINDEX as u32, 0, 1),
        ret(deny),
        ret(libc::SECCOMP_RET_ALLOW),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_and_grandchild_have_only_the_assigned_network() {
        // Use the ordinary socket API from a descendant, independently of
        // curl's own DNS, interface and proxy settings.
        let probe = r#"
import socket as s, sys
mode=sys.argv[1]
def blocked(operation):
    try:
        operation()
    except PermissionError:
        return
    raise AssertionError('operation unexpectedly allowed')
for family in (s.AF_INET,s.AF_INET6):
    blocked(lambda:s.socket(family,s.SOCK_DGRAM))
    if mode=='bridge':
        with s.socket(family,s.SOCK_STREAM) as conn:
            assert conn.getsockopt(s.SOL_SOCKET,s.SO_BINDTODEVICE,16)==b'lo\0'
            blocked(lambda:conn.setsockopt(s.SOL_SOCKET,s.SO_BINDTODEVICE,b''))
    elif mode=='wg':
        try:
            conn=s.socket(family,s.SOCK_STREAM)
        except PermissionError:
            continue
        with conn:
            assert conn.getsockopt(s.SOL_SOCKET,s.SO_BINDTODEVICE,16)==b'wg0\0'
            blocked(lambda:conn.setsockopt(s.SOL_SOCKET,s.SO_BINDTODEVICE,b'lo\0'))
    else:
        blocked(lambda:s.socket(family,s.SOCK_STREAM))
if mode=='tor':
    s.socket(s.AF_UNIX,s.SOCK_STREAM).close()
else:
    blocked(lambda:s.socket(s.AF_UNIX,s.SOCK_STREAM))
"#;
        for (policy, mode) in [
            (Egress::Bridge, "bridge"),
            (Egress::WireGuard, "wg"),
            (Egress::UnixOnly, "tor"),
            (Egress::Offline, "offline"),
            (Egress::LinkInfo, "link"),
        ] {
            let mut child = Command::new("sh");
            child.args([
                "-c",
                r#"python3 -I -c "$1" "$2" && exit 0 || exit 1"#,
                "test",
                probe,
                mode,
            ]);
            policy.enforce(&mut child).unwrap();
            assert!(child.status().unwrap().success(), "{mode}");
        }
    }
}
