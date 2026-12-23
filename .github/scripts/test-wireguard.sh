#!/bin/bash
# The peer is a test fixture on a disposable Docker network. No external VPN.
set -euo pipefail
cleanup() {
  docker logs zentrale-wg || true
  docker rm -fv zentrale-wg zentrale-peer >/dev/null 2>&1 || true
  docker network rm zentrale-wg-ci >/dev/null 2>&1 || true
}
trap cleanup EXIT
docker network create --subnet 172.29.231.0/24 zentrale-wg-ci >/dev/null
docker run -d --name zentrale-peer --network zentrale-wg-ci --ip 172.29.231.254 \
  --cap-add NET_ADMIN --entrypoint sleep zentrale:ci infinity
docker run -d --name zentrale-wg --network zentrale-wg-ci --cap-add NET_ADMIN --cap-add SYS_ADMIN \
  --security-opt apparmor:unconfined --sysctl net.ipv4.conf.all.rp_filter=2 \
  -p 127.0.0.1:18083:8080 zentrale:ci
url=http://127.0.0.1:18083/
wait_for_zentrale() {
  # Docker can reset accepted connections until the web listener opens.
  curl --retry 30 --retry-all-errors --retry-delay 1 --max-time 3 -fsS "$url" >/dev/null
}
wait_for_zentrale
python3 - <<'PY'
import http.cookiejar, json, subprocess, urllib.request

def peer(*args, data=None):
    return subprocess.check_output(['docker','exec','-i','zentrale-peer',*args],input=data,text=True).strip()

client = peer('wg','genkey')
public = peer('wg','pubkey',data=client+'\n')
peer('ip','link','add','wg0','type','wireguard')
peer('sh','-ec','wg genkey | wg set wg0 private-key /dev/stdin listen-port 51820')
peer('wg','set','wg0','peer',public,'allowed-ips','10.23.0.2/32')
peer('ip','address','add','10.23.0.1/24','dev','wg0')
peer('ip','link','set','wg0','up')
profile = f'''[Interface]
PrivateKey = {client}
Address = 10.23.0.2/32
DNS = 10.23.0.1
[Peer]
PublicKey = {peer('wg','show','wg0','public-key')}
Endpoint = 172.29.231.254:51820
AllowedIPs = 0.0.0.0/0
PersistentKeepalive = 1
'''
api = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
def query(q, **variables):
    req=urllib.request.Request('http://127.0.0.1:18083/graphql',json.dumps({'query':q,'variables':variables}).encode(),{'Content-Type':'application/json'})
    result=api.open(req, timeout=30).read()
    assert client.encode() not in result
    value=json.loads(result)
    assert not value.get('errors'),value
    return value['data']
query('mutation{setup(username:"alice",password:"test password for CI",commitIdentity:{name:"Alice",email:"alice@example.org"})}')
change='mutation($action:String!,$profile:String){configureVpn(action:$action,profile:$profile){state endpoint}}'
for action,state in [('probe','verified'),('save','off'),('enable','active'),('disable','off'),('enable','active')]:
    result=query(change,action=action,**({'profile':profile} if action in ('probe','save') else {}))
    assert result['configureVpn']['state']==state, result
PY
# Restore the encrypted policy before the web listener opens.
docker restart zentrale-wg >/dev/null
wait_for_zentrale
docker exec zentrale-wg sh -ec '
  grep -Eq "^Uid:[[:space:]]+10001" /proc/1/status
  grep -Eq "^CapEff:[[:space:]]+0+$" /proc/1/status
  grep -Fx "nameserver 10.23.0.1" /etc/resolv.conf
  grep -F "nameserver 127.0.0.11" /opt/zentrale/direct/etc/resolv.conf
  ip route get 172.29.231.1 uid 10001 | grep "dev wg0"
  ip route get 172.29.231.1 uid 10002 | grep "dev eth0"
  ip route get 192.0.2.5 | grep "dev wg0"
  ip route get 172.29.231.254 mark 51820 | grep "dev eth0"
  ip link del wg0
  nft list chain inet zentrale output | grep "policy drop"
'
curl -fsS --max-time 3 "$url" >/dev/null
