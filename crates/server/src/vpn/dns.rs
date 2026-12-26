//! No system resolver. Both transports use the operator's numeric VPN
//! nameserver, and the interface is bound before the first packet.
use super::{Route, invalid, valid_ip};
use simple_dns::{
    CLASS, Name, OPCODE, Packet, PacketFlag, Question, RCODE, TYPE, header_buffer, rdata::RData,
};
use std::{
    io::Result,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpSocket, TcpStream, UdpSocket},
    time::timeout,
};

impl Route {
    pub(super) async fn tcp(&self, dest: SocketAddr) -> Result<TcpStream> {
        let socket = if dest.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        socket.bind_device(Some(self.device))?;
        socket.connect(dest).await
    }

    async fn lookup(&self, dns: SocketAddr, host: &str, kind: TYPE) -> Result<Vec<IpAddr>> {
        let id = u16::from_ne_bytes(crate::random().map_err(|_| invalid())?);
        let mut query = Packet::new_query(id);
        query.set_flags(PacketFlag::RECURSION_DESIRED);
        let name = Name::new(host).map_err(|_| invalid())?;
        if !name.is_valid_hostname() {
            return Err(invalid());
        }
        query
            .questions
            .push(Question::new(name, kind.into(), CLASS::IN.into(), false));
        let wire = query.build_bytes_vec().map_err(|_| invalid())?;
        let local: IpAddr = if dns.is_ipv4() {
            Ipv4Addr::UNSPECIFIED.into()
        } else {
            Ipv6Addr::UNSPECIFIED.into()
        };
        let socket = UdpSocket::bind(SocketAddr::new(local, 0)).await?;
        socket.bind_device(Some(self.device))?;
        socket.connect(dns).await?;
        socket.send(&wire).await?;
        let mut buf = vec![0; 4096];
        let n = socket.recv(&mut buf).await?;
        buf.truncate(n);
        if header_buffer::id(&buf) != Ok(id) {
            return Err(invalid());
        }
        if header_buffer::has_flags(&buf, PacketFlag::TRUNCATION).map_err(|_| invalid())? {
            let mut stream = self.tcp(dns).await?;
            stream.write_u16(wire.len() as u16).await?;
            stream.write_all(&wire).await?;
            buf.resize(stream.read_u16().await? as usize, 0);
            stream.read_exact(&mut buf).await?;
        }
        answers(&query, &buf)
    }

    pub(super) async fn resolve(&self, host: &str) -> Result<Vec<IpAddr>> {
        if let Some((name, ip)) = &self.pin
            && name.eq_ignore_ascii_case(host)
        {
            return Ok(vec![*ip]);
        }
        let dns = self.dns.ok_or_else(invalid)?;
        let ask = |kind| timeout(Duration::from_secs(4), self.lookup(dns, host, kind));
        let (a, aaaa) = tokio::join!(ask(TYPE::A), ask(TYPE::AAAA));
        let ips: Vec<_> = [a, aaaa]
            .into_iter()
            .filter_map(|r| r.ok()?.ok())
            .flatten()
            .collect();
        if ips.is_empty() {
            return Err(invalid());
        }
        Ok(ips)
    }
}

fn answers(query: &Packet<'_>, buf: &[u8]) -> Result<Vec<IpAddr>> {
    let reply = Packet::parse(buf).map_err(|_| invalid())?;
    let [q] = reply.questions.as_slice() else {
        return Err(invalid());
    };
    let sent = &query.questions[0];
    if reply.id() != query.id()
        || !reply.has_flags(PacketFlag::RESPONSE)
        || reply.has_flags(PacketFlag::TRUNCATION)
        || reply.opcode() != OPCODE::StandardQuery
        || reply.rcode() != RCODE::NoError
        || q.qname != sent.qname
        || q.qclass != sent.qclass
        || q.qtype != sent.qtype
    {
        return Err(invalid());
    }
    let mut name = &q.qname;
    for _ in 0..=8 {
        let mut alias = None;
        let mut ips = Vec::new();
        for rr in &reply.answers {
            if rr.class != CLASS::IN || &rr.name != name {
                continue;
            }
            let ip: IpAddr = match &rr.rdata {
                RData::CNAME(to) => {
                    alias = Some(&to.0);
                    continue;
                }
                RData::A(v) if q.qtype == TYPE::A.into() => Ipv4Addr::from(v.address).into(),
                RData::AAAA(v) if q.qtype == TYPE::AAAA.into() => Ipv6Addr::from(v.address).into(),
                _ => continue,
            };
            if valid_ip(ip) {
                ips.push(ip)
            }
        }
        if let Some(next) = alias {
            name = next;
        } else {
            return Ok(ips);
        }
    }
    Err(invalid())
}

#[cfg(test)]
mod tests {
    use super::*;
    use simple_dns::{
        ResourceRecord,
        rdata::{A, CNAME},
    };
    use tokio::{net::TcpListener, process::Command};

    #[tokio::test]
    async fn truncated_dns_stays_on_the_same_interface_and_resolver() {
        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = tcp.local_addr().unwrap();
        let udp = UdpSocket::bind(addr).await.unwrap();
        let route = Route {
            device: b"lo",
            pin: None,
            dns: Some(addr),
        };
        let resolver = async {
            let mut query = [0; 512];
            let (n, peer) = udp.recv_from(&mut query).await.unwrap();
            let query = &query[..n];
            let mut reply = Packet::parse(query).unwrap().into_reply();
            assert_eq!(reply.questions[0].qname, Name::new("example.test").unwrap());
            reply.set_flags(PacketFlag::TRUNCATION);
            udp.send_to(&reply.build_bytes_vec().unwrap(), peer)
                .await
                .unwrap();
            let (mut client, _) = tcp.accept().await.unwrap();
            let mut raw = vec![0; client.read_u16().await.unwrap() as usize];
            client.read_exact(&mut raw).await.unwrap();
            assert_eq!(query, raw);
            let mut reply = Packet::parse(&raw).unwrap().into_reply();
            let alias = Name::new("alias.test").unwrap();
            let a = |ip| {
                RData::A(A {
                    address: u32::from_be_bytes(ip),
                })
            };
            reply.answers = vec![
                ResourceRecord::new(
                    Name::new("unrelated.test").unwrap(),
                    CLASS::IN,
                    10,
                    a([192, 0, 2, 1]),
                ),
                ResourceRecord::new(
                    reply.questions[0].qname.clone(),
                    CLASS::IN,
                    10,
                    RData::CNAME(CNAME(alias.clone())),
                ),
                ResourceRecord::new(alias, CLASS::IN, 10, a([192, 0, 2, 2])),
            ];
            let result = reply.build_bytes_vec_compressed().unwrap();
            client.write_u16(result.len() as u16).await.unwrap();
            client.write_all(&result).await.unwrap();
        };
        let request = async {
            let answer = route.lookup(addr, "example.test", TYPE::A).await.unwrap();
            assert_eq!(answer, [IpAddr::from([192, 0, 2, 2])]);
        };
        timeout(Duration::from_secs(5), async {
            tokio::join!(resolver, request);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn curl_child_uses_vpn_dns_and_cannot_fall_back_on_failure() {
        let dns = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let route = Route {
            device: b"lo",
            pin: None,
            dns: Some(dns.local_addr().unwrap()),
        };
        let mut cmd = Command::new("sh");
        cmd.env_clear()
            .env("NO_PROXY", "*")
            .env("http_proxy", "http://127.0.0.1:1")
            .args(["-c", "curl -qs --max-time 5 http://another.invalid/"])
            .kill_on_drop(true);
        let _tunnel = route.bind(&mut cmd).unwrap();
        let resolver = async {
            let mut kinds = Vec::new();
            for _ in 0..2 {
                let mut buf = [0; 512];
                let (n, peer) = dns.recv_from(&mut buf).await.unwrap();
                let mut reply = Packet::parse(&buf[..n]).unwrap().into_reply();
                let q = &reply.questions[0];
                assert_eq!(q.qname, Name::new("another.invalid").unwrap());
                kinds.push(q.qtype);
                *reply.rcode_mut() = RCODE::ServerFailure;
                dns.send_to(&reply.build_bytes_vec().unwrap(), peer)
                    .await
                    .unwrap();
            }
            assert!(kinds.contains(&TYPE::A.into()) && kinds.contains(&TYPE::AAAA.into()));
        };
        let (_, status) = timeout(Duration::from_secs(7), async {
            tokio::join!(resolver, cmd.status())
        })
        .await
        .unwrap();
        assert!(!status.unwrap().success());
    }
}
