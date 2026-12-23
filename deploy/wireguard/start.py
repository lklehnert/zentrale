"""Install the full tunnel before starting any application process."""

import base64
import configparser
import ipaddress
import os
from pathlib import Path
import stat
import subprocess
import sys


# Policy routing handles even directly connected LAN destinations. Allow only
# WireGuard's encrypted datagrams and replies to inbound web connections out on
# the original route. Block Docker's embedded DNS before its OUTPUT DNAT rule.
FIREWALL = """
table inet zentrale {
    chain route {
        type route hook output priority mangle; policy accept;
        ip daddr 127.0.0.11 drop
        ct direction reply tcp sport 8080 meta mark set 51820
    }
    chain output {
        type filter hook output priority filter; policy drop;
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
    if (not allowed <= defaults or not families <= {n.version for n in allowed}
            or any(a.is_loopback or a.is_unspecified or a.version not in families for a in dns)):
        raise ValueError()
    host, port = peer["Endpoint"].rsplit(":", 1)
    endpoint = ipaddress.ip_address(host.removeprefix("[").removesuffix("]"))
    if "%" in host or not 1 <= int(port) <= 65535:
        raise ValueError()
    endpoint = f"[{endpoint}]" if endpoint.version == 6 else str(endpoint)
    mtu = interface.getint("MTU", 1420)
    if not 1280 <= mtu <= 65535:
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
    subprocess.run(args, input=data, text=True, check=True, stderr=subprocess.DEVNULL)


def configure(profile, resolv):
    addresses, dns, mtu, config = parse_profile(profile)
    run("nft", "-f", "-", data=FIREWALL)
    run("ip", "link", "add", "wg0", "type", "wireguard")
    run("wg", "setconf", "wg0", "/dev/stdin", data=config)
    for address in addresses:
        run("ip", "address", "add", str(address), "dev", "wg0", "noprefixroute")
    run("ip", "link", "set", "wg0", "mtu", str(mtu), "up")
    for version in sorted({a.version for a in addresses}):
        family = f"-{version}"
        run("ip", family, "route", "add", "default", "dev", "wg0", "table", "51820")
        run("ip", family, "rule", "add", "pref", "100", "not", "fwmark", "51820", "lookup", "51820")
    resolv.write_text("".join(f"nameserver {address}\n" for address in dns))


def main():
    path = Path("/run/secrets/wg.conf")
    try:
        info = path.stat()
        if not stat.S_ISREG(info.st_mode) or info.st_uid != 0 or info.st_mode & 0o077:
            raise ValueError()
        configure(path.read_text(), Path("/etc/resolv.conf"))
    except (OSError, ValueError, KeyError, configparser.Error, subprocess.CalledProcessError):
        sys.exit("WireGuard setup failed. Check profile, root-only permissions, kernel support and NET_ADMIN.")
    os.execvp("setpriv", ["setpriv", "--reuid=10001", "--regid=10001", "--keep-groups",
                          "--bounding-set=-all", "--no-new-privs", "/usr/local/bin/zentrale", *sys.argv[1:]])


if __name__ == "__main__":
    main()
