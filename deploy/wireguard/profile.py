"""Validate the chat-only WireGuard profile."""

import base64
import configparser
import ipaddress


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
