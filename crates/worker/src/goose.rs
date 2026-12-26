//! Ephemeral Goose CLI profile. Landlock limits TCP connections to the
//! bridge port and execution to the statically linked Goose binary.
use std::{
    env, fs, io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{DirBuilderExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::Command,
};

pub const TOOL_LIMIT: usize = 8;

pub struct Profile(PathBuf);
impl Drop for Profile {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            eprintln!("unable to release Goose profile")
        }
    }
}

impl Profile {
    pub fn new(id: &str) -> io::Result<Self> {
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let dir = PathBuf::from(format!(
            "/dev/shm/zentrale-goose-{}-{id}",
            std::process::id()
        ));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let profile = Self(dir);
        let mut info = std::mem::MaybeUninit::uninit();
        let fd = fs::File::open(&profile.0)?;
        // SAFETY: fstatfs writes info on success and the descriptor stays open.
        if !unsafe {
            libc::fstatfs(fd.as_raw_fd(), info.as_mut_ptr()) == 0
                && info.assume_init().f_type as u64 == 0x01021994
        } {
            return Err(io::Error::other("Goose requires tmpfs"));
        }
        fs::write(
            profile.0.join("prompt"),
            "Use the conversation and tools supplied by Zentrale.",
        )?;
        Ok(profile)
    }

    pub fn command(&self, port: u16, token: &str, tools: bool) -> io::Result<Command> {
        let path = PathBuf::from(
            env::var_os("ZENTRALE_GOOSE_BINARY")
                .unwrap_or_else(|| "/opt/zentrale/worker/goose".into()),
        )
        .canonicalize()?;
        let url = format!("http://127.0.0.1:{port}");
        let mut cmd = Command::new(&path);
        cmd.env_clear()
            .current_dir(&self.0)
            .env("HOME", &self.0)
            .env("TMPDIR", &self.0)
            .env("GOOSE_PROVIDER", "openai")
            .env("SSL_CERT_FILE", "/etc/ssl/certs/ca-certificates.crt")
            .env("SSL_CERT_DIR", &self.0)
            .env("GOOSE_MODEL", "zentrale")
            .env("OPENAI_HOST", &url)
            .env("OPENAI_API_KEY", token)
            .env("OPENAI_TIMEOUT", "3600")
            .env("GOOSE_MODE", "auto")
            // The bridge owns model context. Internal summaries must never
            // turn into extra model requests during a tool round.
            .env("GOOSE_AUTO_COMPACT_THRESHOLD", "0.0")
            .env("GOOSE_SYSTEM_PROMPT_FILE_PATH", self.0.join("prompt"))
            .env("GOOSE_DISABLE_KEYRING", "true")
            .env("GOOSE_TELEMETRY_OFF", "true")
            .env("GOOSE_DISABLE_SESSION_NAMING", "true")
            .env("RUST_LOG", "off")
            .args([
                "run",
                "--quiet",
                "--no-profile",
                "--no-session",
                "--max-turns",
                &(TOOL_LIMIT + 1).to_string(),
                "--instructions",
                "-",
            ]);
        if tools {
            cmd.arg("--with-streamable-http-extension")
                .arg(format!("{url}/mcp timeout=3600"));
        }
        restrict(&mut cmd, &path, &self.0, port)?;
        crate::egress::Egress::Bridge.enforce(&mut cmd)?;
        Ok(cmd)
    }
}

// Landlock ABI 4 (Linux 6.7). Prepare descriptors before fork. The child
// applies only its own restriction, with no inherited filesystem grants.
fn restrict(cmd: &mut Command, binary: &Path, dir: &Path, port: u16) -> io::Result<()> {
    const EXEC: u64 = 1;
    const READ: u64 = 4;
    const FS: u64 = (1 << 15) - 1;
    const CONNECT: u64 = 2;
    let check = |n: libc::c_long| {
        if n < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(n)
        }
    };
    let attrs = [FS, 3u64];
    // SAFETY: the two u64 fields are the v4 ruleset ABI. All pointers
    // remain live through each syscall. Only successful fds become owned.
    unsafe {
        let fd = check(libc::syscall(
            libc::SYS_landlock_create_ruleset,
            attrs.as_ptr(),
            size_of_val(&attrs),
            0,
        ))?;
        let rules = OwnedFd::from_raw_fd(fd as i32);
        for (path, rights) in [
            (dir, FS & !EXEC),
            (binary, EXEC | READ),
            (Path::new("/dev/urandom"), READ),
            (Path::new("/etc/ssl/certs/ca-certificates.crt"), READ),
        ] {
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH)
                .open(path)?;
            let rule = [rights, file.as_raw_fd() as u64];
            check(libc::syscall(
                libc::SYS_landlock_add_rule,
                rules.as_raw_fd(),
                1,
                rule.as_ptr(),
                0,
            ))?;
        }
        let net = [CONNECT, port as u64];
        check(libc::syscall(
            libc::SYS_landlock_add_rule,
            rules.as_raw_fd(),
            2,
            net.as_ptr(),
            0,
        ))?;
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
                || libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0) < 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}
