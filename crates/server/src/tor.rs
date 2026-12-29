//! On-demand Tor client. The proxy has no TCP listener. curl passes the
//! original host to Tor and retains HTTPS certificate verification.
use super::*;
use std::{
    io::{Error, Result},
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    process::Stdio,
};
use tokio::process::{Child, Command};

#[derive(Default)]
pub struct Tor(tokio::sync::Mutex<Option<Client>>);

struct Client {
    root: PathBuf,
    child: Child,
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn unavailable() -> Error {
    Error::other("Tor unavailable")
}

impl Tor {
    pub fn supports(e: &endpoint::Endpoint) -> bool {
        e.url.parse::<Uri>().is_ok_and(|uri| {
            uri.scheme_str() == Some("https")
                && uri.host().is_some_and(|h| {
                    h.len() <= 253
                        && h.contains('.')
                        && h.parse::<std::net::IpAddr>().is_err()
                        && h.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.'))
                })
        })
    }

    pub async fn bind(&self, cmd: &mut Command) -> Result<()> {
        let socket = self.socket().await?;
        proxy(cmd, &socket)
    }

    pub async fn socket(&self) -> Result<PathBuf> {
        let mut slot = self.0.lock().await;
        if let Some(client) = slot.as_mut()
            && client.child.try_wait()?.is_some()
        {
            *slot = None;
        }
        if slot.is_none() {
            let root = PathBuf::from(format!(
                "/dev/shm/zentrale-tor-{}",
                id().map_err(|_| unavailable())?
            ));
            std::fs::DirBuilder::new().mode(0o700).create(&root)?;
            let child = Command::new(
                env::var_os("ZENTRALE_TOR_BINARY").unwrap_or_else(|| "/usr/bin/tor".into()),
            )
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .args([
                "-f",
                "-",
                "--ClientOnly",
                "1",
                "--SafeSocks",
                "1",
                "--ClientRejectInternalAddresses",
                "1",
                "--ClientDNSRejectInternalAddresses",
                "1",
                "--AvoidDiskWrites",
                "1",
                "--DataDirectory",
            ])
            .arg(&root)
            .arg("--SocksPort")
            .arg(format!("unix:{}/socks IsolateSOCKSAuth", root.display()))
            .arg("--__OwningControllerProcess")
            .arg(std::process::id().to_string())
            .spawn()
            .inspect_err(|_| {
                let _ = std::fs::remove_dir(&root);
            })?;
            *slot = Some(Client { root, child });
        }
        let client = slot.as_mut().ok_or_else(unavailable)?;
        let socket = client.root.join("socks");
        for _ in 0..100 {
            if client.child.try_wait()?.is_some() {
                return Err(unavailable());
            }
            if socket.exists() {
                return Ok(socket);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err(unavailable())
    }
}

fn proxy(cmd: &mut Command, socket: &std::path::Path) -> Result<()> {
    let identity = id().map_err(|_| unavailable())?;
    crate::local_proxy(cmd, socket, &format!("{identity}:tor@"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::UnixListener,
    };

    #[tokio::test]
    async fn curl_passes_the_unresolved_hostname_to_the_isolated_socket() {
        let socket = PathBuf::from(format!("/tmp/zentrale-socks-{}", id().unwrap()));
        let listener = UnixListener::bind(&socket).unwrap();
        let mut cmd = Command::new("sh");
        cmd.env_clear()
            .env("NO_PROXY", "*")
            .env("http_proxy", "http://127.0.0.1:1")
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .args(["-c", "curl -qs --max-time 5 http://model.invalid:8443/path"]);
        proxy(&mut cmd, &socket).unwrap();
        let child = cmd.spawn().unwrap();
        let result = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await;
        std::fs::remove_file(socket).unwrap();
        let (mut client, _) = result.unwrap().unwrap();
        let mut buf = [0; 255];
        assert_eq!(client.read_u8().await.unwrap(), 5);
        let len = client.read_u8().await.unwrap() as usize;
        client.read_exact(&mut buf[..len]).await.unwrap();
        assert!(buf[..len].contains(&2));
        client.write_all(&[5, 2]).await.unwrap();
        assert_eq!(client.read_u8().await.unwrap(), 1);
        for size in [32, 3] {
            assert_eq!(client.read_u8().await.unwrap() as usize, size);
            client.read_exact(&mut buf[..size]).await.unwrap();
        }
        client.write_all(&[1, 0]).await.unwrap();
        client.read_exact(&mut buf[..5]).await.unwrap();
        assert_eq!(&buf[..5], &[5, 1, 0, 3, 13]);
        client.read_exact(&mut buf[..13]).await.unwrap();
        assert_eq!(&buf[..13], b"model.invalid");
        assert_eq!(client.read_u16().await.unwrap(), 8443);
        client
            .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        let n = client.read(&mut buf).await.unwrap();
        assert!(buf[..n].starts_with(b"GET /path "));
        client
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            .await
            .unwrap();
        let result = child.wait_with_output().await.unwrap();
        assert!(result.status.success());
        assert_eq!(result.stdout, b"ok");
    }
}
