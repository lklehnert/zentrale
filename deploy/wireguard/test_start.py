import base64
import unittest
from unittest.mock import Mock, patch

import start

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


class WireGuardTests(unittest.TestCase):
    def test_reject_unsafe_profiles_before_network_changes(self):
        for profile in (PROFILE + 'PostUp = false', PROFILE.replace('192.0.2.1', 'vpn.example'),
                        PROFILE.replace('0.0.0.0/0', '10.0.0.0/8'), PROFILE.replace('10.1.0.1', '127.0.0.11'),
                        PROFILE.replace('10.1.0.1', '::1'), PROFILE.replace(KEY, 'bad'),
                        PROFILE.replace('DNS = 10.1.0.1', 'PreUp = echo test')):
            with self.subTest(profile=profile), patch.object(start, 'run') as run:
                with self.assertRaises((ValueError, KeyError)):
                    start.configure(profile, Mock())
                run.assert_not_called()

    def test_full_tunnel_and_resolver(self):
        for dual in (False, True):
            profile = PROFILE
            if dual:
                profile = profile.replace('/32', '/32, fd00::2/128').replace('/0', '/0, ::/0').replace('192.0.2.1', '[2001:db8::1]')
            with self.subTest(dual=dual), patch.object(start, 'run') as run:
                resolv = Mock()
                start.configure(profile, resolv)
                calls = run.call_args_list
                self.assertEqual(calls[0].args, ('nft', '-f', '-'))
                rules = calls[0].kwargs['data']
                for rule in ('policy drop', '127.0.0.11 drop', 'ct direction reply tcp sport 8080', '"wg0"'):
                    self.assertIn(rule, rules)
                self.assertNotIn(KEY, str([c.args for c in calls]))
                self.assertIn(KEY, calls[2].kwargs['data'])
                self.assertEqual(sum('rule' in c.args for c in calls), 2 if dual else 1)
                for family in (['-4', '-6'] if dual else ['-4']):
                    run.assert_any_call('ip', family, 'route', 'add', 'default', 'dev', 'wg0', 'table', '51820')
                    run.assert_any_call('ip', family, 'rule', 'add', 'pref', '100', 'not', 'fwmark', '51820', 'lookup', '51820')
                resolv.write_text.assert_called_once_with('nameserver 10.1.0.1\n')
