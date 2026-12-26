import base64
import unittest
from unittest.mock import patch


KEY = base64.b64encode(bytes(range(32))).decode()
PROFILE = f'''[Interface]
PrivateKey = {KEY}
Address = 10.1.0.2/32
DNS = 10.1.0.1
[Peer]
PublicKey = {KEY}
AllowedIPs = 0.0.0.0/0
Endpoint = 192.0.2.1:51820
'''


class ChatOnlyRouteTests(unittest.TestCase):
    def test_routes_apply_only_to_sockets_bound_to_wireguard(self):
        import entrypoint
        import profile as wireguard
        from types import SimpleNamespace

        content = PROFILE
        file = SimpleNamespace(
            stat=lambda: SimpleNamespace(st_mode=0o100600, st_uid=0, st_size=len(content)),
            read_text=lambda: content,
        )
        with patch.object(entrypoint, "runpy") as loader:
            loader.run_path.return_value = {"parse_profile": wireguard.parse_profile}
            calls = []
            resolver = entrypoint.configure(file, lambda *args, **kw: calls.append(args))
        self.assertIn(resolver, content)
        self.assertTrue(any("oif" in entry and "wg0" in entry for entry in calls))
        self.assertFalse(any("nft" in entry or "fwmark" in entry for entry in calls))
