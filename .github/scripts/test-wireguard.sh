#!/bin/bash
# Exercise routing in disposable container namespaces with no external peer.
set -euo pipefail
profile=$(mktemp)
cleanup() {
  docker logs zentrale-wg || true
  docker rm -f zentrale-wg >/dev/null 2>&1 || true
  docker network rm zentrale-wg-ci >/dev/null 2>&1 || true
  rm -f "$profile"
}
trap cleanup EXIT
docker network create --subnet 172.29.231.0/24 zentrale-wg-ci >/dev/null
docker run --rm --network none --entrypoint sh zentrale:ci -ec '
  echo "[Interface]"
  echo "PrivateKey = $(wg genkey)"
  echo "Address = 10.23.0.2/32"
  echo "DNS = 10.23.0.1"
  echo "[Peer]"
  echo "PublicKey = $(wg genkey | wg pubkey)"
  echo "Endpoint = 172.29.231.254:51820"
  echo "AllowedIPs = 0.0.0.0/0"
  echo "PersistentKeepalive = 0"
' > "$profile"
sudo chown root:root "$profile"
docker run -d --name zentrale-wg --network zentrale-wg-ci --user 0:10001 --cap-add NET_ADMIN \
  --sysctl net.ipv4.conf.all.rp_filter=2 -v "$profile:/run/secrets/wg.conf:ro" \
  -p 127.0.0.1:18083:8080 --entrypoint python3 zentrale:ci -I /opt/zentrale/wireguard.py \
  -addr :8080 -db :memory: -frontend /app/frontend
curl --retry 20 --retry-connrefused --retry-delay 1 --max-time 3 -fsS http://127.0.0.1:18083/ >/dev/null
docker exec zentrale-wg sh -ec '
  grep -Eq "^Uid:[[:space:]]+10001" /proc/1/status
  grep -Eq "^CapEff:[[:space:]]+0+$" /proc/1/status
  grep -Fx "nameserver 10.23.0.1" /etc/resolv.conf
  ip route get 172.29.231.1 | grep "dev wg0"
  ip route get 192.0.2.5 | grep "dev wg0"
  ip route get 172.29.231.254 mark 51820 | grep "dev eth0"
  ip link del wg0
  nft list chain inet zentrale output | grep "policy drop"
'
curl -fsS --max-time 3 http://127.0.0.1:18083/ >/dev/null
