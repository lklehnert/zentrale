"""Keep WireGuard control on a private inherited socket outside the web process."""

import base64
import configparser
import hashlib
import ipaddress
import json
import os
import socket
import time
from pathlib import Path
import stat
import subprocess
import sys


# Policy routing handles even directly connected LAN destinations. Allow only
# the direct dialer's UID, encrypted datagrams and replies to inbound web
# connections on the original route. Block Docker DNS before OUTPUT DNAT.
FIREWALL = """
table inet zentrale {
    chain route {
        type route hook output priority mangle; policy accept;
        meta skuid 10002 accept
        ip daddr 127.0.0.11 drop
        ct direction reply tcp sport 8080 meta mark set 51820
    }
    chain output {
        type filter hook output priority filter; policy drop;
        meta skuid 10002 accept
        oifname { "lo", "wg0" } accept
        meta mark 51820 meta l4proto udp accept
        meta mark 51820 ct direction reply tcp sport 8080 accept
        ip6 hoplimit 255 icmpv6 type { nd-neighbor-solicit, nd-neighbor-advert } accept
    }
}
"""


def parse_profile(text):
    profile = configparser.ConfigParser(interpolation=None, inline_comment_prefixes=("#",))
    profile.read_string(text)
    if profile.defaults() or set(profile.sections()) != {"Interface", "Peer"}:
        raise ValueError()
    interface, peer = profile["Interface"], profile["Peer"]
    if set(interface) - {"privatekey", "address", "dns", "mtu", "listenport"} or set(peer) - {
        "publickey", "presharedkey", "allowedips", "endpoint", "persistentkeepalive"
    }:
        raise ValueError()
    addresses = [ipaddress.ip_interface(a.strip()) for a in interface["Address"].split(",")]
    dns = [ipaddress.ip_address(a.strip()) for a in interface["DNS"].split(",")]
    allowed = {ipaddress.ip_network(a.strip()) for a in peer["AllowedIPs"].split(",")}
    families = {a.version for a in addresses}
    defaults = {ipaddress.ip_network("0.0.0.0/0"), ipaddress.ip_network("::/0")}
    if (any("%" in str(a) or a.ip.is_loopback or a.ip.is_unspecified or a.ip.is_multicast for a in addresses)
            or any("%" in str(a) or a.is_multicast for a in dns)
            or not allowed <= defaults or not families <= {n.version for n in allowed}
            or any(a.is_loopback or a.is_unspecified or a.version not in families for a in dns)):
        raise ValueError()
    host, port = peer["Endpoint"].rsplit(":", 1)
    endpoint = ipaddress.ip_address(host.removeprefix("[").removesuffix("]"))
    if ("%" in host or endpoint.is_loopback or endpoint.is_unspecified or endpoint.is_multicast
            or not 1 <= int(port) <= 65535):
        raise ValueError()
    endpoint = f"[{endpoint}]" if endpoint.version == 6 else str(endpoint)
    mtu = interface.getint("MTU", 1420)
    if (not 1280 <= mtu <= 65535 or not 0 <= interface.getint("ListenPort", 0) <= 65535
            or not 0 <= peer.getint("PersistentKeepalive", 25) <= 65535):
        raise ValueError()

    def key(value):
        data = base64.b64decode(value, validate=True)
        if len(data) != 32 or not any(data):
            raise ValueError()
        return value

    # Pass only canonical wg(8) fields on stdin. No profile commands, key
    # material in argv/environment, on-disk derivatives or endpoint DNS lookup.
    config = ["[Interface]", "PrivateKey = " + key(interface["PrivateKey"]), "FwMark = 51820",
              f'ListenPort = {interface.getint("ListenPort", 0)}', "[Peer]",
              "PublicKey = " + key(peer["PublicKey"]), f"Endpoint = {endpoint}:{int(port)}",
              "AllowedIPs = " + ", ".join(sorted(map(str, allowed))),
              f'PersistentKeepalive = {peer.getint("PersistentKeepalive", 25)}']
    if "PresharedKey" in peer:
        config.append("PresharedKey = " + key(peer["PresharedKey"]))
    return addresses, dns, mtu, "\n".join(config) + "\n"


def run(*args, data=None):
    return subprocess.run(args, input=data, text=True, check=True, timeout=4,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout


def describe(parsed):
    addresses, dns, _, config = parsed
    endpoint = next(line.split(" = ")[1] for line in config.splitlines() if line.startswith("Endpoint = "))
    return {"endpoint": endpoint, "addresses": ", ".join(map(str, addresses)), "dns": ", ".join(map(str, dns))}


def latest(device):
    result = run("wg", "show", device, "latest-handshakes").strip().split()
    return int(result[1]) if len(result) == 2 else 0


def probe(parsed):
    # No addresses, routes or DNS changes. The peer must answer an authenticated
    # keepalive on a temporary interface before we switch the live tunnel.
    config = "\n".join("PersistentKeepalive = 1" if line.startswith("PersistentKeepalive = ") else line
                       for line in parsed[3].splitlines() if not line.startswith("ListenPort = ")) + "\n"
    run("ip", "link", "add", "wg-check", "type", "wireguard")
    try:
        run("wg", "setconf", "wg-check", "/dev/stdin", data=config)
        run("ip", "link", "set", "wg-check", "up")
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            if latest("wg-check"):
                return True
            time.sleep(0.25)
        return False
    finally:
        run("ip", "link", "del", "wg-check")


class Controller:
    def __init__(self, resolv, backup):
        self.resolv = resolv
        # Docker can preserve the rewritten resolver across a container restart.
        # The original belongs to this container, never the persistent data volume.
        self.backup = backup
        self.guarded = False
        self.rules = set()
        self.direct = set()
        self.fingerprint = None
        self.link = False
        self.active = False

    def clear_routes(self):
        self.active = False
        self.fingerprint = None
        for family in sorted(self.rules):
            run("ip", family, "rule", "del", "pref", "100", "not", "fwmark", "51820", "lookup", "51820")
            self.rules.remove(family)
        if self.link:
            # An administrator or a failed device may already have removed it.
            if any(name == "wg0" for _, name in socket.if_nameindex()):
                run("ip", "link", "del", "wg0")
            self.link = False

    def guard(self):
        if not self.guarded:
            run("nft", "-f", "-", data=FIREWALL)
            self.guarded = True

    def enable(self, parsed):
        addresses, dns, mtu, config = parsed
        self.guard()
        # The firewall stays installed during every change and after failures.
        self.clear_routes()
        run("ip", "link", "add", "wg0", "type", "wireguard")
        self.link = True
        run("wg", "setconf", "wg0", "/dev/stdin", data=config)
        for address in addresses:
            run("ip", "address", "add", str(address), "dev", "wg0", "noprefixroute")
        run("ip", "link", "set", "wg0", "mtu", str(mtu), "up")
        for version in sorted({a.version for a in addresses}):
            family = f"-{version}"
            if family not in self.direct:
                run("ip", family, "rule", "add", "pref", "90", "uidrange", "10002-10002", "lookup", "main")
                self.direct.add(family)
            run("ip", family, "route", "add", "default", "dev", "wg0", "table", "51820")
            run("ip", family, "rule", "add", "pref", "100", "not", "fwmark", "51820", "lookup", "51820")
            self.rules.add(family)
        if not self.backup.exists():
            self.backup.write_bytes(self.resolv.read_bytes())
        self.resolv.write_text("".join(f"nameserver {address}\n" for address in dns))
        self.active = True
        self.fingerprint = hashlib.sha256(config.encode()).digest()

    def disable(self):
        self.clear_routes()
        for family in sorted(self.direct):
            run("ip", family, "rule", "del", "pref", "90", "uidrange", "10002-10002", "lookup", "main")
            self.direct.remove(family)
        if self.backup.exists():
            self.resolv.write_bytes(self.backup.read_bytes())
            self.backup.unlink()
        if self.guarded:
            run("nft", "delete", "table", "inet", "zentrale")
            self.guarded = False

    def status(self):
        if not self.guarded:
            return {"state": "off"}
        if not self.active:
            return {"state": "blocked"}
        try:
            handshake = latest("wg0")
        except (OSError, ValueError, subprocess.SubprocessError):
            return {"state": "blocked"}
        return {"state": "active", "handshake": handshake}

    def handle(self, request):
        try:
            action = request["action"]
            if action == "status":
                return self.status()
            if action == "guard":
                self.guard()
                return {}
            if action == "disable":
                self.disable()
                return self.status()
            if action not in ("validate", "probe", "apply"):
                return {"error": "invalid"}
            parsed = parse_profile(request["profile"])
        except (TypeError, KeyError, ValueError, AttributeError, configparser.Error):
            return {"error": "invalid"}
        if action == "probe":
            # A second device using the live key can steal the peer's endpoint.
            if self.active and self.fingerprint == hashlib.sha256(parsed[3].encode()).digest():
                handshake = self.status().get("handshake", 0)
                if handshake and 0 <= time.time() - handshake < 180:
                    return describe(parsed)
            if not probe(parsed):
                return {"error": "handshake"}
        if action == "apply":
            self.enable(parsed)
        return describe(parsed)


def serve(channel, controller):
    with channel.makefile("rb") as reader:
        while True:
            line = reader.readline(131073)
            if not line or len(line) > 131072 or not line.endswith(b"\n"):
                return
            try:
                result = controller.handle(json.loads(line))
            except (OSError, ValueError, subprocess.SubprocessError):
                # Never relay subprocess diagnostics, profile fragments or keys.
                result = {"error": "system"}
            channel.sendall(json.dumps(result).encode() + b"\n")


def main():
    os.umask(0o077)
    if len(sys.argv) != 3 or sys.argv[1] != "--control":
        sys.exit("Use the single-container entrypoint for WireGuard")
    controller = Controller(Path("/etc/resolv.conf"), Path("/run/zentrale-resolv.original"))
    path = Path("/run/secrets/wg.conf")
    if path.exists():
        try:
            info = path.stat()
            if not stat.S_ISREG(info.st_mode) or info.st_uid != 0 or info.st_mode & 0o077:
                raise ValueError()
            controller.enable(parse_profile(path.read_text()))
        except (OSError, ValueError, KeyError, configparser.Error, subprocess.SubprocessError):
            sys.exit("WireGuard setup failed. Check profile, root-only permissions, kernel support and NET_ADMIN.")
    with socket.socket(fileno=int(sys.argv[2])) as channel:
        serve(channel, controller)


if __name__ == "__main__":
    main()
