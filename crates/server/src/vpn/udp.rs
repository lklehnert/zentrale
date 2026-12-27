//! UDP framing for the VM's SOCKS tunnel. Sockets always bind to WireGuard.
use super::{Route, invalid, valid_ip};
use std::collections::HashSet;
use std::io::Result;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{UdpSocket, UnixStream};
use tokio::sync::Mutex;
use tokio::time::timeout;

const DATAGRAM: usize = 65_507;
const IDLE: Duration = Duration::from_secs(90);

async fn address(input: &mut (impl AsyncRead + Unpin)) -> Result<(SocketAddr, u8)> {
    let (ip, len) = match input.read_u8().await? {
        1 => (IpAddr::from(input.read_u32().await?.to_be_bytes()), 10),
        4 => (IpAddr::from(input.read_u128().await?.to_be_bytes()), 22),
        _ => return Err(invalid()),
    };
    Ok((
        SocketAddr::new(ip.to_canonical(), input.read_u16().await?),
        len,
    ))
}

async fn read(
    input: &mut (impl AsyncRead + Unpin),
    data: &mut [u8],
) -> Result<(SocketAddr, usize)> {
    let size = usize::from(input.read_u16().await?);
    let header = input.read_u8().await?;
    let (dest, expected) = address(input).await?;
    if size > data.len() || header != expected || !valid_ip(dest.ip()) || dest.port() == 0 {
        return Err(invalid());
    }
    input.read_exact(&mut data[..size]).await?;
    Ok((dest, size))
}

async fn write(
    output: &mut (impl AsyncWrite + Unpin),
    from: SocketAddr,
    data: &[u8],
) -> Result<()> {
    let mut frame = Vec::with_capacity(data.len() + 22);
    frame.extend_from_slice(&(data.len() as u16).to_be_bytes());
    match from.ip().to_canonical() {
        IpAddr::V4(ip) => {
            frame.extend([10, 1]);
            frame.extend(ip.octets());
        }
        IpAddr::V6(ip) => {
            frame.extend([22, 4]);
            frame.extend(ip.octets());
        }
    }
    frame.extend(from.port().to_be_bytes());
    frame.extend_from_slice(data);
    output.write_all(&frame).await
}

impl Route {
    pub(super) async fn udp_socket(&self, ipv4: bool) -> Result<UdpSocket> {
        let local = if ipv4 {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            IpAddr::V6(Ipv6Addr::UNSPECIFIED)
        };
        let socket = UdpSocket::bind(SocketAddr::new(local, 0)).await?;
        socket.bind_device(Some(self.device))?;
        Ok(socket)
    }

    pub(super) async fn relay_udp(&self, client: &mut UnixStream) -> Result<()> {
        let (mut input, mut output) = client.split();
        let sockets = [self.udp_socket(true).await?, self.udp_socket(false).await?];
        let allowed = Mutex::new(HashSet::new());
        let outbound = async {
            let mut data = vec![0; DATAGRAM];
            loop {
                let (dest, count) = timeout(IDLE, read(&mut input, &mut data)).await??;
                let mut addresses = allowed.lock().await;
                if addresses.len() >= 64 && !addresses.contains(&dest) {
                    return Err(invalid());
                }
                addresses.insert(dest);
                drop(addresses);
                sockets[usize::from(dest.is_ipv6())]
                    .send_to(&data[..count], dest)
                    .await?;
            }
        };
        let inbound = async {
            let mut v4 = vec![0; DATAGRAM];
            let mut v6 = vec![0; DATAGRAM];
            loop {
                let (from, data) = tokio::select! {
                    packet = sockets[0].recv_from(&mut v4) => {
                        let (n, from) = packet?;
                        (from, &v4[..n])
                    }
                    packet = sockets[1].recv_from(&mut v6) => {
                        let (n, from) = packet?;
                        (from, &v6[..n])
                    }
                };
                let from = SocketAddr::new(from.ip().to_canonical(), from.port());
                if allowed.lock().await.contains(&from) {
                    timeout(IDLE, write(&mut output, from, data)).await??;
                }
            }
        };
        tokio::select! {
            result = outbound => result,
            result = inbound => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn relay_framing_keeps_udp_datagram_boundaries() {
        let mut bytes = Vec::new();
        let dest = "192.0.2.19:53".parse().unwrap();
        write(&mut bytes, dest, b"dns").await.unwrap();
        assert_eq!(bytes, [0, 3, 10, 1, 192, 0, 2, 19, 0, 53, 100, 110, 115]);
        let mut data = [0; 8];
        assert_eq!(
            read(&mut bytes.as_slice(), &mut data).await.unwrap(),
            (dest, 3)
        );
        bytes[2] = 9;
        assert!(read(&mut bytes.as_slice(), &mut data).await.is_err());
    }
}
