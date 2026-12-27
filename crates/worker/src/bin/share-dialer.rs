//! This UID alone has the direct route and the LAN resolver.
use std::{
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    os::unix::net::UnixStream,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use zentrale_worker::{serve, tunnel, until};

fn main() -> io::Result<()> {
    let active = Arc::new(());
    serve(
        Path::new("/run/share-dialer/direct.sock"),
        0o660,
        |client| {
            if Arc::strong_count(&active) <= 64 {
                let slot = active.clone();
                thread::spawn(move || {
                    let _slot = slot;
                    let _ = relay(client);
                });
            }
        },
    )
}

fn relay(mut client: UnixStream) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut read = |mut buf: &mut [u8]| -> io::Result<()> {
        while !buf.is_empty() {
            client.set_read_timeout(Some(until(deadline)?))?;
            let n = client.read(buf)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            buf = &mut buf[n..];
        }
        Ok(())
    };
    let mut length = [0; 2];
    read(&mut length)?;
    let length = u16::from_be_bytes(length) as usize;
    if !(1..=512).contains(&length) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut address = vec![0; length];
    read(&mut address)?;
    let host = std::str::from_utf8(&address).map_err(|_| io::ErrorKind::InvalidData)?;
    for addr in host.to_socket_addrs()? {
        if let Ok(peer) = TcpStream::connect_timeout(&addr, until(deadline)?) {
            client.set_write_timeout(Some(until(deadline)?))?;
            client.write_all(&[1])?;
            return tunnel(
                client,
                peer,
                None,
                Some(Instant::now() + Duration::from_secs(600)),
            );
        }
    }
    Err(io::ErrorKind::NotConnected.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Shutdown, TcpListener};

    #[test]
    fn direct_round_trip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = listener.local_addr().unwrap().to_string();
        let (mut client, server) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let proxy = thread::spawn(|| relay(server));
        client
            .write_all(&(target.len() as u16).to_be_bytes())
            .unwrap();
        client.write_all(target.as_bytes()).unwrap();
        let mut ack = [0];
        client.read_exact(&mut ack).unwrap();
        assert_eq!(ack, [1]);
        let (mut peer, _) = listener.accept().unwrap();
        let task = thread::spawn(move || {
            let mut data = Vec::new();
            peer.read_to_end(&mut data).unwrap();
            peer.write_all(&data).unwrap();
        });
        let data = vec![42; 512 * 1024];
        client.write_all(&data).unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let mut output = Vec::new();
        client.read_to_end(&mut output).unwrap();
        assert_eq!(output, data);
        task.join().unwrap();
        proxy.join().unwrap().unwrap();
    }
    #[test]
    fn rejects_invalid_lengths() {
        for n in [0u16, 513] {
            let (mut client, server) = UnixStream::pair().unwrap();
            client.write_all(&n.to_be_bytes()).unwrap();
            assert_eq!(
                relay(server).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }
}
