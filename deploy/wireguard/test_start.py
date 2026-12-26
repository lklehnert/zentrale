import base64
import json
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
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
                    start.Controller(Mock(), Mock()).enable(start.parse_profile(profile))
                run.assert_not_called()

    def test_full_tunnel_and_resolver(self):
        for dual in (False, True):
            profile = PROFILE
            if dual:
                profile = profile.replace('/32', '/32, fd00::2/128').replace('/0', '/0, ::/0').replace('192.0.2.1', '[2001:db8::1]')
            with self.subTest(dual=dual), patch.object(start, 'run') as run:
                resolv = Mock()
                start.Controller(resolv, Mock()).enable(start.parse_profile(profile))
                calls = run.call_args_list
                self.assertEqual(calls[0].args, ('nft', '-f', '-'))
                rules = calls[0].kwargs['data']
                for rule in ('policy drop', '127.0.0.11 drop', 'ct direction reply tcp sport 8080', '"wg0"'):
                    self.assertIn(rule, rules)
                self.assertNotIn(KEY, str([c.args for c in calls]))
                self.assertIn(KEY, calls[2].kwargs['data'])
                self.assertEqual(sum('rule' in c.args for c in calls), 4 if dual else 2)
                self.assertEqual(rules.count('meta skuid 10002 accept'), 2)
                self.assertLess(rules.index('meta skuid 10002 accept'), rules.index('127.0.0.11 drop'))
                for family in (['-4', '-6'] if dual else ['-4']):
                    run.assert_any_call('ip', family, 'rule', 'add', 'pref', '90', 'uidrange', '10002-10002', 'lookup', 'main')
                    run.assert_any_call('ip', family, 'route', 'add', 'default', 'dev', 'wg0', 'table', '51820')
                    run.assert_any_call('ip', family, 'rule', 'add', 'pref', '100', 'not', 'fwmark', '51820', 'lookup', '51820')
                resolv.write_text.assert_called_once_with('nameserver 10.1.0.1\n')

    def test_probe_does_not_edit_routes_or_dns(self):
        with patch.object(start, 'run', return_value='pubkey 42') as run:
            controller = start.Controller(Mock(), Mock())
            info = controller.handle({'action': 'probe', 'profile': PROFILE})
            self.assertEqual(info['endpoint'], '192.0.2.1:51820')
            self.assertNotIn(KEY, str(info))
            self.assertEqual(controller.status(), {'state': 'off'})
            self.assertEqual(run.call_args.args, ('ip', 'link', 'del', 'wg-check'))
            self.assertTrue(all('wg-check' in c.args and KEY not in str(c.args) for c in run.call_args_list))
            controller.resolv.write_text.assert_not_called()
            run.reset_mock()
            with patch.object(start, 'latest', side_effect=OSError()):
                with self.assertRaises(OSError):
                    start.probe(start.parse_profile(PROFILE))
            self.assertEqual(run.call_args.args, ('ip', 'link', 'del', 'wg-check'))

    def test_switch_failure_keeps_firewall_and_disable_restores_dns_last(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(start, 'run') as run, \
                patch.object(start.socket, 'if_nameindex', return_value=[(1, 'wg0')]):
            resolv = Path(tmp) / 'resolv.conf'
            resolv.write_text('nameserver 127.0.0.11\n')
            controller = start.Controller(resolv, Path(tmp) / 'backup')
            controller.enable(start.parse_profile(PROFILE))
            controller.enable(start.parse_profile(PROFILE.replace('10.1.0.1', '10.1.0.3')))
            self.assertEqual(resolv.read_text(), 'nameserver 10.1.0.3\n')
            self.assertEqual(sum(c.args[0] == 'nft' for c in run.call_args_list), 1)

            def fail_setup(*args, **kwargs):
                if 'setconf' in args:
                    raise subprocess.CalledProcessError(1, 'wg')
            run.side_effect = fail_setup
            with self.assertRaises(subprocess.CalledProcessError):
                controller.enable(start.parse_profile(PROFILE))
            self.assertEqual(controller.status()['state'], 'blocked')
            self.assertEqual(sum(c.args[0] == 'nft' for c in run.call_args_list), 1)
            controller.disable()
            self.assertEqual(resolv.read_text(), 'nameserver 127.0.0.11\n')
            self.assertFalse(controller.backup.exists())
            self.assertEqual(run.call_args.args, ('nft', 'delete', 'table', 'inet', 'zentrale'))
            self.assertEqual(controller.status()['state'], 'off')

    def test_control_channel_redacts_profiles_and_process_errors(self):
        client, helper = socket.socketpair()
        with client, helper, client.makefile('rb') as reader, patch.object(start, 'run', side_effect=OSError(KEY)):
            thread = threading.Thread(target=start.serve, args=(helper, start.Controller(Mock(), Mock())))
            thread.start()
            try:
                for action, expected in [('validate', None), ('probe', 'system'), ('unknown', 'invalid')]:
                    client.sendall(json.dumps({'action': action, 'profile': PROFILE}).encode() + b'\n')
                    reply = reader.readline()
                    self.assertNotIn(KEY.encode(), reply)
                    self.assertEqual(json.loads(reply).get('error'), expected)
            finally:
                client.shutdown(socket.SHUT_WR)
                thread.join(2)
            self.assertFalse(thread.is_alive())


class ChatOnlyRouteTests(unittest.TestCase):
    def test_routes_apply_only_to_sockets_bound_to_wireguard(self):
        import entrypoint
        from types import SimpleNamespace

        profile = PROFILE
        file = SimpleNamespace(
            stat=lambda: SimpleNamespace(st_mode=0o100600, st_uid=0, st_size=len(profile)),
            read_text=lambda: profile,
        )
        with patch.object(entrypoint, "runpy") as loader:
            loader.run_path.return_value = {"parse_profile": start.parse_profile}
            calls = []
            resolver = entrypoint.configure(file, lambda *args, **kw: calls.append(args))
        self.assertIn(resolver, profile)
        self.assertTrue(any("oif" in entry and "wg0" in entry for entry in calls))
        self.assertFalse(any("nft" in entry or "fwmark" in entry for entry in calls))
