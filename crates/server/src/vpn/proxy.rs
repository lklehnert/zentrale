//! One local SOCKS5 listener per operation. The task owns every relay and
//! is cancelled with the caller, including on steering or a closed socket.
use super::{Route, invalid, valid_ip};
use std::{
    io::Result,
    net::{IpAddr, SocketAddr},
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpStream, UnixListener, UnixStream},
    process::Command,
    task::{JoinHandle, JoinSet},
    time::timeout,
};

pub struct Tunnel {
    dir: PathBuf,
    task: JoinHandle<()>,
}
impl Tunnel {
    pub fn socket(&self) -> PathBuf {
        self.dir.join("socks")
    }
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Route {
    pub fn bind(&self, cmd: &mut Command) -> Result<Tunnel> {
        let tunnel = self.listen()?;
        crate::local_proxy(cmd, &tunnel.socket(), "")?;
        Ok(tunnel)
    }

    pub fn listen(&self) -> Result<Tunnel> {
        self.listen_with_policy(false)
    }

    pub fn bind_public(&self, cmd: &mut Command) -> Result<Tunnel> {
        let tunnel = self.listen_with_policy(true)?;
        crate::local_proxy(cmd, &tunnel.socket(), "")?;
        Ok(tunnel)
    }

    fn listen_with_policy(&self, public_web: bool) -> Result<Tunnel> {
        let dir = PathBuf::from(format!(
            "/dev/shm/zentrale-vpn-{}",
            crate::id().map_err(|_| invalid())?
        ));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let socket = dir.join("socks");
        let listener = UnixListener::bind(&socket).inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&dir);
        })?;
        let route = self.clone();
        let mut changed = route.changed.clone();
        let task = tokio::spawn(async move {
            let mut active = JoinSet::new();
            let reconfigured = async move {
                if let Some(changed) = &mut changed {
                    let _ = changed.changed().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            tokio::pin!(reconfigured);
            loop {
                tokio::select! {
                    _ = &mut reconfigured => break,
                    accepted=listener.accept(), if active.len()<128 => {
                        let Ok((client,_)) = accepted else {break};
                        active.spawn(route.clone().relay(client, public_web));
                    }
                    _=active.join_next(),if !active.is_empty()=>(),
                }
            }
        });
        Ok(Tunnel { dir, task })
    }

    async fn relay(self, mut client: UnixStream, public_web: bool) -> Result<()> {
        const CONNECTED: &[u8] = &[5, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        let Ok(Ok(upstream)) = timeout(
            Duration::from_secs(14),
            self.connect(&mut client, public_web),
        )
        .await
        else {
            return client.write_all(&[5, 4, 0, 1, 0, 0, 0, 0, 0, 0]).await;
        };
        client.write_all(CONNECTED).await?;
        if let Some(mut upstream) = upstream {
            copy_bidirectional(&mut client, &mut upstream).await?;
            Ok(())
        } else {
            self.relay_udp(&mut client).await
        }
    }

    async fn connect(
        &self,
        client: &mut UnixStream,
        public_web: bool,
    ) -> Result<Option<TcpStream>> {
        if client.read_u8().await? != 5 {
            return Err(invalid());
        }
        let mut methods = vec![0; client.read_u8().await? as usize];
        client.read_exact(&mut methods).await?;
        if !methods.contains(&0) {
            return Err(invalid());
        }
        client.write_all(&[5, 0]).await?;
        let mut header = [0; 4];
        client.read_exact(&mut header).await?;
        if !public_web && matches!(header, [5, 5, 0, 1 | 4]) {
            // UDP over TCP starts with a SOCKS address. Actual destinations
            // are carried in each frame rather than the handshake.
            let mut ignored = [0; 18];
            let len = if header[3] == 1 { 6 } else { 18 };
            client.read_exact(&mut ignored[..len]).await?;
            return Ok(None);
        }
        let ips = match header {
            [5, 1, 0, 3] => {
                let mut raw = vec![0; client.read_u8().await? as usize];
                client.read_exact(&mut raw).await?;
                let host = std::str::from_utf8(&raw).map_err(|_| invalid())?;
                self.resolve(host.trim_end_matches('.')).await?
            }
            [5, 1, 0, 1] => vec![IpAddr::from(client.read_u32().await?.to_be_bytes())],
            [5, 1, 0, 4] => vec![IpAddr::from(client.read_u128().await?.to_be_bytes())],
            _ => return Err(invalid()),
        };
        let port = client.read_u16().await?;
        if public_web
            && (!matches!(port, 80 | 443) || ips.iter().any(|ip| !crate::routes::public_ip(*ip)))
        {
            return Err(invalid());
        }
        for ip in ips {
            if valid_ip(ip)
                && let Ok(Ok(stream)) =
                    timeout(Duration::from_secs(3), self.tcp(SocketAddr::new(ip, port))).await
            {
                return Ok(Some(stream));
            }
        }
        Err(invalid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_profile_change_closes_existing_relay_streams() {
        let (active, changed) = tokio::sync::watch::channel(());
        let tunnel = Route {
            device: b"lo",
            pin: None,
            dns: None,
            changed: Some(changed),
        }
        .listen()
        .unwrap();
        let mut client = UnixStream::connect(tunnel.socket()).await.unwrap();
        client.write_all(&[5, 1, 0]).await.unwrap();
        let mut choice = [0; 2];
        client.read_exact(&mut choice).await.unwrap();
        assert_eq!(choice, [5, 0]);
        drop(active);
        assert_eq!(
            timeout(Duration::from_secs(2), client.read(&mut choice))
                .await
                .unwrap()
                .unwrap(),
            0
        );
    }
}
