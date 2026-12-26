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
impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Route {
    pub fn bind(&self, cmd: &mut Command) -> Result<Tunnel> {
        let dir = PathBuf::from(format!(
            "/dev/shm/zentrale-vpn-{}",
            crate::id().map_err(|_| invalid())?
        ));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let socket = dir.join("socks");
        let listener = UnixListener::bind(&socket)
            .and_then(|listener| {
                crate::local_proxy(cmd, &socket, "")?;
                Ok(listener)
            })
            .inspect_err(|_| {
                let _ = std::fs::remove_dir_all(&dir);
            })?;
        let route = self.clone();
        let task = tokio::spawn(async move {
            let mut active = JoinSet::new();
            loop {
                tokio::select! {
                    accepted=listener.accept(), if active.len()<16 => {
                        let Ok((client,_)) = accepted else {break};
                        active.spawn(route.clone().relay(client));
                    }
                    _=active.join_next(),if !active.is_empty()=>(),
                }
            }
        });
        Ok(Tunnel { dir, task })
    }

    async fn relay(self, mut client: UnixStream) -> Result<()> {
        let Ok(Ok(mut upstream)) =
            timeout(Duration::from_secs(14), self.connect(&mut client)).await
        else {
            return client.write_all(&[5, 4, 0, 1, 0, 0, 0, 0, 0, 0]).await;
        };
        client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        copy_bidirectional(&mut client, &mut upstream).await?;
        Ok(())
    }

    async fn connect(&self, client: &mut UnixStream) -> Result<TcpStream> {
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
        for ip in ips {
            if valid_ip(ip)
                && let Ok(Ok(stream)) =
                    timeout(Duration::from_secs(3), self.tcp(SocketAddr::new(ip, port))).await
            {
                return Ok(stream);
            }
        }
        Err(invalid())
    }
}
