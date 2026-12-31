"""Loopback integration with disposable OpenSSH identities and a real Git tree."""
import base64
import contextlib
import hashlib
import http.cookiejar
import http.server
import io
import json
import os
from pathlib import Path
import pwd
import shlex
import signal
import socket
import subprocess
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.parse
import urllib.request
import zipfile

HOST = "127.0.0.1"


def port():
    with socket.socket() as sock:
        sock.bind((HOST, 0))
        return sock.getsockname()[1]


@contextlib.contextmanager
def process(*argv, **options):
    with subprocess.Popen(argv, **options) as child:
        try:
            yield child
        finally:
            child.terminate()


class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.requests.append(request)
        msg = request["messages"][-1]
        interruption = ("Wait for revocation", "Worker interrupted")
        latest_input = next(
            (m["content"] for m in reversed(request["messages"]) if m["role"] == "user"), None
        )
        if msg.get("tool_call_id") == "shell-probe" and latest_input in interruption:
            self.server.waiting.set()
            self.server.release.wait(timeout=20)
            self.server.ended.set()
            if latest_input == "Wait for revocation":
                return
        prompt = msg.get("content")
        tool = msg.get("tool_call_id")
        if prompt == "Read README":
            url = shlex.quote(self.server.repository_url)
            command = (
                "set -e; temp=$(mktemp -d); trap 'rm -rf -- \"$temp\"' EXIT; "
                f'git clone --quiet -- {url} "$temp/repo"; '
                'cat "$temp/repo/README.md"; '
                'printf "agent change\\n" > "$temp/repo/README.md"; '
                'git -C "$temp/repo" -c user.name=fixture -c user.email=ci@example.test commit -qam "Agent change"; '
                'git -C "$temp/repo" push --quiet origin HEAD:refs/heads/agent-branch'
            )
            fn = dict(name="run_shell", arguments=json.dumps(dict(command=command)))
            delta, reason = {"tool_calls":[dict(index=0, type="function", id="git-probe", function=fn)]}, "tool_calls"
        elif prompt in ("VM shell", *interruption):
            fn = dict(name="run_shell", arguments=json.dumps(dict(command="printf %s workspace-marker")))
            delta, reason = {"tool_calls":[dict(index=0, type="function", id="shell-probe", function=fn)]}, "tool_calls"
        elif prompt == "Deliver workspace archive":
            archive = "import zipfile; z=zipfile.ZipFile('bundle.zip','w'); z.writestr('bytes.bin',bytes(range(256))); z.close()"
            command = "python3 -c " + shlex.quote(archive) + " && ln -s ../outside.txt link.txt"
            fn = dict(name="run_shell", arguments=json.dumps(dict(command=command)))
            delta, reason = {"tool_calls":[dict(index=0, type="function", id="create-archive", function=fn)]}, "tool_calls"
        elif isinstance(prompt, list) and prompt[0].get("text") == "Read binary uploads":
            assert all(part["type"] == "text" for part in prompt)
            first, second = [json.loads(part["text"]) for part in prompt[1:]]
            assert first["filename"] == second["filename"] == "Prüfdatei #1.bin"
            assert first["vm_path"] == "$ZENTRALE_INPUTS/1/Pr_fdatei__1.bin"
            assert second["vm_path"] == "$ZENTRALE_INPUTS/2/Pr_fdatei__1.bin"
            command = 'sha256sum < "' + first["vm_path"] + '"; sha256sum < "' + second["vm_path"] + '"'
            fn = dict(name="run_shell", arguments=json.dumps(dict(command=command)))
            delta, reason = {"tool_calls":[dict(index=0, type="function", id="hash-uploads", function=fn)]}, "tool_calls"
        elif tool in ("create-archive", "deliver-archive"):
            path = "bundle.zip" if tool == "create-archive" else "link.txt"
            key = "deliver-archive" if tool == "create-archive" else "deliver-link"
            if tool == "create-archive" and not getattr(self.server, "sent_duplicate", False):
                self.server.sent_duplicate = True
                key = tool  # Never execute a different function under an already used receipt.
            fn = dict(name="deliver_file", arguments=json.dumps(dict(name=path, path=path)))
            delta, reason = {"tool_calls":[dict(index=0, type="function", id=key, function=fn)]}, "tool_calls"
        else:
            reply = {"git-probe": "Git completed", "shell-probe": "Shell completed"}.get(tool, "Remote answer")
            delta, reason = {"content": reply}, "stop"
        event = dict(choices=[dict(delta=delta, finish_reason=reason)])
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        self.wfile.write(f"data: {json.dumps(event)}\n\ndata: [DONE]\n\n".encode())


@unittest.skipUnless(os.getenv("ZENTRALE_TEST_SSHD"), "requires matching OpenSSH suite")
class RepositoryTest(unittest.TestCase):
    def api(self, op, **args):
        req = urllib.request.Request(
            self.base + "/api", json.dumps(dict(query=op, variables=args)).encode(),
            {"Origin": self.base, "Content-Type": "application/json"},
        )
        try:
            with self.http.open(req, timeout=15) as result:
                return json.load(result)
        except urllib.error.HTTPError as error:
            with error:
                message = error.read().decode()
            if error.code not in (400, 403):
                self.fail(f"{op}: {error.code} {message}")
            raise ValueError(f"{op}: {message}") from error

    def test_scoped_ssh(self):
        ssh = Path(os.environ["ZENTRALE_TEST_SSHD"]).resolve().parent
        user = pwd.getpwuid(os.getuid()).pw_name
        with contextlib.ExitStack() as stack:
            root = Path(stack.enter_context(tempfile.TemporaryDirectory()))
            repo = root / "repo"
            subprocess.run(["git", "init", "-q", repo], check=True)
            (repo / "README.md").write_text("only committed contents\n")
            subprocess.run(["git", "add", "."], cwd=repo, check=True)
            subprocess.run(["git", "-c", "user.name=fixture", "-c", "user.email=ci@example.test",
                            "commit", "-qm", "test"], cwd=repo, check=True)
            (repo / "README.md").write_text("uncommitted")
            subprocess.run([ssh/"ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", root/"host"], check=True)
            endpoint = port()
            (root / "sshd_config").write_text(f"""
ListenAddress {HOST}
Port {endpoint}
HostKey {root}/host
PidFile {root}/sshd.pid
AuthorizedKeysFile {root}/keys
PasswordAuthentication no
KbdInteractiveAuthentication no
AuthenticationMethods publickey
StrictModes no
AllowTcpForwarding local
AllowAgentForwarding no
AllowStreamLocalForwarding yes
AllowUsers {user}
SshdSessionPath {ssh}/sshd-session
SshdAuthPath {ssh}/sshd-auth
LogLevel ERROR
""")
            daemon = stack.enter_context(process(ssh/"sshd", "-D", "-e", "-f", root/"sshd_config"))
            model = stack.enter_context(http.server.HTTPServer((HOST, 0), Model))
            model.requests = []
            model.waiting, model.release, model.ended = (threading.Event() for _ in range(3))
            threading.Thread(target=model.serve_forever, daemon=True).start()
            stack.callback(model.shutdown)
            stack.callback(model.release.set)
            address = f"{HOST}:{port()}"
            self.base = "http://" + address
            self.http = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
            env = dict(PATH=os.environ["PATH"], ZENTRALE_SSH_KEYGEN=str(ssh/"ssh-keygen"),
                       ZENTRALE_SSH=str(ssh/"ssh"), ZENTRALE_MODEL="fixture",
                       ZENTRALE_CHAT_URL=f"http://{HOST}:{model.server_port}/v1/chat/completions")
            if "ZENTRALE_GOOSE_BINARY" in os.environ:
                env["ZENTRALE_GOOSE_BINARY"] = os.environ["ZENTRALE_GOOSE_BINARY"]
            frontend = Path("frontend/dist")
            server = stack.enter_context(process(os.environ.get("ZENTRALE_BINARY", "target/debug/zentrale"),
                "-addr", address, "-db", root / "test.db", "-frontend", frontend, env=env))
            for _ in range(100):
                try:
                    self.api("status")
                    break
                except urllib.error.URLError:
                    time.sleep(.05)
            self.assertIsNone(daemon.poll())
            self.api("setup", username="admin", password="ci-only-test-password",
                     identity=dict(name="Fixture", email="test@example.test"))
            self.assertEqual(self.api("webSettings")["webSettings"], {"provider": "duckduckgo", "keySet": False})
            for provider in ("brave", "parallel", "tinfoil"):
                with self.assertRaises(ValueError):
                    self.api("saveWebSettings", provider=provider)
                expected = {"provider": provider, "keySet": True}
                if provider == "parallel":
                    expected["fast"] = True
                self.assertEqual(
                    self.api("saveWebSettings", provider=provider, key="only-a-fixture")["saveWebSettings"],
                    expected,
                )
                self.assertTrue(self.api("saveWebSettings", provider=provider)["saveWebSettings"]["keySet"])
                if provider == "parallel":
                    basic = dict(expected, fast=False)
                    result = self.api("saveWebSettings", provider=provider, fast=False,
                                      endpoint="https://unused.invalid/search", zdr=False)
                    self.assertEqual(result["saveWebSettings"], basic)
                    self.assertEqual(self.api("saveWebSettings", provider=provider)["saveWebSettings"], basic)
                    with self.assertRaises(ValueError):
                        self.api("saveWebSettings", provider=provider, fast="advanced")
                    self.assertEqual(self.api("webSettings")["webSettings"], basic)
                    self.assertEqual(self.api("saveWebSettings", provider=provider, fast=True)["saveWebSettings"], expected)
            with self.assertRaises(ValueError):
                self.api("saveWebSettings", provider="searxng", endpoint="http://localhost")
            search = self.api("saveWebSettings", provider="searxng", endpoint="https://search.example.test/search")
            self.assertFalse(search["saveWebSettings"]["keySet"])
            self.api("saveWebSettings", provider="duckduckgo")
            with self.assertRaises(ValueError):
                self.api("saveSmaugSettings", url="http://fixture.invalid/rewrite", auth="none")
            with self.assertRaises(ValueError):
                self.api("saveSmaugSettings", url="https://fixture.invalid/rewrite", auth="modal", key="fake-id")
            self.assertTrue(self.api("saveSmaugSettings", url="https://fixture.invalid",
                                    auth="modal", key="synthetic-smaug-key", secret="synthetic-smaug-secret")
                            ["saveSmaugSettings"]["active"])
            self.assertNotIn("synthetic-smaug", json.dumps(self.api("smaugSettings")))
            self.assertFalse(self.api("saveSmaugSettings", url="")["saveSmaugSettings"]["active"])
            with self.assertRaises(ValueError):
                self.api("configureGitConnection", input=dict(
                    name="Untrusted", kind="gitlab", baseUrl="https://git.example.test",
                    token="synthetic-git-token",
                ))
            for kind, base, global_scope in (("github", "", False),
                                             ("gitlab", "https://git.example.test", True)):
                connection = self.api("configureGitConnection", input={
                    "name": kind, "kind": kind, "baseUrl": base, "global": global_scope,
                    "token": "synthetic-git-token",
                })["configureGitConnection"]
                self.assertEqual(connection["ownerId"], "" if global_scope else "initial-admin")
                self.assertNotIn("synthetic-git-token", json.dumps(connection))
            connections = self.api("gitConnections")["gitConnections"]
            self.assertEqual([x["kind"] for x in connections], ["github", "gitlab"])
            self.assertNotIn("synthetic-git-token", json.dumps(connections))
            self.assertEqual(len(self.api("gitConnections", **{"global": True})["gitConnections"]), 1)
            self.api("saveUser", input=dict(
                username="other", name="Other", role="user", monthlyTokenLimit=0, monthlyCostLimit=0,
            ), password="separate-fixture-password")
            admin_http = self.http
            self.http = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
            try:
                self.api("login", username="other", password="separate-fixture-password")
                with self.assertRaises(ValueError):
                    self.api("disconnectGitConnection", id=connections[0]["id"])
                with self.assertRaises(ValueError):
                    self.api("disconnectGitConnection", id=connections[1]["id"])
            finally:
                self.http = admin_http
            self.assertTrue(self.api("disconnectGitConnection", id=connections[0]["id"])["disconnectGitConnection"])
            self.assertEqual(self.api("gitConnections")["gitConnections"], [connections[1]])
            self.assertTrue(self.api("disconnectGitConnection", id=connections[1]["id"])["disconnectGitConnection"])
            chat = self.api("createConversation", requireVpn=False)["createConversation"]["id"]
            catalog = self.api("gitRepositories", chat=chat)["gitRepositories"]
            self.assertEqual(catalog["items"], [])
            self.assertFalse(catalog["connected"])
            self.assertFalse(catalog["hasMore"])
            agent = self.api("conversationKeys", id=chat)["conversationKeys"]["publicKey"]
            key = self.api("generateSSHKey", personal=True)["generateSSHKey"]
            self.assertNotEqual(key["publicKey"], agent)
            self.assertNotIn("PRIVATE KEY", json.dumps(key))
            # The chat identity may only access this particular Git repository.
            serve = root / "serve"
            serve.write_text(f"""#!/bin/sh
case "$SSH_ORIGINAL_COMMAND" in
"printf 'Zentrale SSH ready"*) test ! -f {root}/slow-pool || sleep 2
  exec /bin/sh -c "$SSH_ORIGINAL_COMMAND" ;;
"git-upload-pack '{repo}'") exec git-upload-pack {repo} ;;
"git-receive-pack '{repo}'") exec git-receive-pack {repo} ;;
*) exit 1 ;;
esac
""")
            serve.chmod(0o700)
            git_key = f'restrict,command="{serve}" {agent}\n'
            (root / "keys").write_text(git_key)
            line = f"[{HOST}]:{endpoint} " + (root / "host.pub").read_text().strip()
            url = f"ssh://{user}@{HOST}:{endpoint}{repo}"
            self.api("setConversationRepository", id=chat, url=url)

            model.repository_url = url
            self.assertEqual(self.api("agentWorkspaces")["agentWorkspaces"], [])
            self.assertEqual(self.api("repositories", id=chat)["agent"]["repositories"][0]["url"], url)
            machine = dict(ownerId="initial-admin", id="worker", user=user, name="Worker",
                           host=HOST, port=endpoint, keyId=key["id"], sandbox="auto", properties=["GPU"], workspaceRoot="~/work")
            self.api("saveMachine", input=machine)
            unchecked = self.api("testMachine", id="worker")["testMachine"]
            self.assertFalse(unchecked["connected"])
            self.assertEqual(unchecked["missingHostKey"], f"[{HOST}]:{endpoint}")
            self.api("trustHostKey", personal=True, publicKey=line, trust="trust")
            self.assertFalse(self.api("testMachine", id="worker")["testMachine"]["connected"])
            # A forced SSH command stands in for the installed worker path.
            worker = root / "machine"
            binary = Path(os.environ.get("ZENTRALE_BINARY", "target/debug/zentrale")).resolve()
            marker = root / "worker.pid"
            guest = root / "guest"
            guest.mkdir()
            (root / "outside.txt").write_text("outside workspace")
            terminal = Path("backend/remote/scripts/terminal.py").resolve()
            launch = base64.b64encode(b"exec /bin/bash --noprofile --norc -i").decode()
            worker.write_text(f"""#!/bin/sh
case "$SSH_ORIGINAL_COMMAND" in
"exec /bin/sh -c "*" sh check "*" gpu"|"exec /bin/sh -c "*" sh preflight "*" gpu") exec {shlex.quote(str(binary))} -vm-worker-version ;;
"exec /bin/sh -c "*" sh serve "*" gpu")
  echo $$ > {marker}
  if test -f {root}/offline; then
    echo $$ >> {root}/offline
    exit 1
  fi
  cd {shlex.quote(str(guest))}
  export ZENTRALE_SANDBOX=microvm
  exec {shlex.quote(str(binary))} -vm-worker-v2 ;;
"exec /bin/sh -c "*" sh terminal "*" gpu")
  cd {shlex.quote(str(root))}
  exec /usr/bin/python3 -BsE {shlex.quote(str(terminal))} {launch} --protocol ;;
"exec /bin/sh -c "*" sh 'usage' "*" cpu")
  test -f {root}/cleared && printf '%s\n' '{{"bytes":0,"exists":false}}' && exit 0
  printf '%s\n' '{{"bytes":65536,"exists":true}}' ;;
"exec /bin/sh -c "*" sh 'clear' "*" cpu")
  : > {root}/cleanup-attempt
  test ! -f {root}/cleanup-offline || exit 1
  : > {root}/cleared
  printf '%s\n' '{{"bytes":0,"exists":false}}' ;;
"exec /bin/sh -c "*" sh 'sizes' "*" cpu")
  exec /usr/bin/python3 -BsE -c 'import json,shlex,sys; print(json.dumps(dict.fromkeys(shlex.split(sys.argv[1])[-2].split(","), 65536)))' "$SSH_ORIGINAL_COMMAND" ;;
*) exec /bin/sh -c "$SSH_ORIGINAL_COMMAND" ;;
esac
""")
            worker.chmod(0o700)
            (root / "keys").write_text(git_key + f'restrict,port-forwarding,command="{worker}" ' + key["publicKey"] + "\n")
            checked = self.api("testMachine", id="worker")["testMachine"]
            self.assertTrue(checked["connected"] and checked["gpuVerified"])
            gateway = self.api("generateSSHKey", personal=True)["generateSSHKey"]
            self.api("saveMachine",input=dict(machine,id="gateway",jumpHostOnly=True,keyId=gateway["id"]))
            with self.assertRaises(ValueError):
                self.api("saveMachine",input=dict(machine,jumps=["worker"]))
            self.api("saveMachine",input=dict(machine,jumps=["gateway"]))
            self.assertFalse(self.api("testMachine",id="worker")["testMachine"]["connected"])
            with (root / "keys").open("a") as keys:
                keys.write('restrict,port-forwarding,command="/bin/false" '+gateway["publicKey"]+"\n")
            with self.assertRaises(ValueError):
                self.api("deleteResource",kind="machine",id="gateway")
            self.api("savePool", input=dict(ownerId="initial-admin", id="pool", name="Pool", memberIds=["worker"]))
            self.assertEqual(
                [(target["kind"], target["id"]) for target in self.api("privateTargets")["targets"]],
                [("pool", "pool"), ("machine", "worker")],
            )
            checked = self.api("testPool", id="pool")["testPool"]["machines"][0]
            self.assertTrue(checked["connected"])
            self.assertTrue(checked["worker"] and checked["preflight"])
            self.assertFalse(checked["gpuVerified"])
            self.api("setConversationTarget", id=chat, target="pool:pool")
            # Add an unavailable member in the slot a fresh hash would choose.
            # The existing chat must still use its original worker.
            spare = port()
            self.api("saveMachine", input=dict(machine, id="spare", name="Spare", port=spare))
            self.api("trustHostKey", personal=True, trust="trust",
                     publicKey=f"[{HOST}]:{spare} " + (root / "host.pub").read_text().strip())
            order = ["spare", "worker"]
            if int(hashlib.sha256(chat.encode()).hexdigest()[:8], 16) % 2:
                order.reverse()
            def pool_members(members):
                return self.api("savePool", input=dict(ownerId="initial-admin", id="pool",
                                                       name="Pool", memberIds=members))
            pool_members(order)
            with self.assertRaises(ValueError):
                pool_members(["spare"])
            self.assertFalse(marker.exists())
            # A fresh workspace must skip an unavailable preferred member.
            self.api("setConversationTarget", id=chat, target="machine:spare")
            pool_members(["spare"])
            self.api("setConversationTarget", id=chat, target="pool:pool")
            pool_members(order)
            with self.assertRaises(ValueError):
                self.api("setConversationVPN", id=chat, required=True)
            self.api("submitInput", id="inspect", agentId=chat, mode="steer", text="Read README")
            for _ in range(120):
                status = self.api("conversation",id=chat)["conversation"]["agent"]
                if status["status"] == "error": self.fail(status["error"])
                if len(model.requests) == 2 and status["status"] == "idle":
                    break
                time.sleep(.1)
            self.assertEqual(len(model.requests), 2)
            result = json.loads(model.requests[1]["messages"][-1]["content"])
            self.assertEqual(result["exitCode"], 0, result)
            self.assertEqual(result["output"], "only committed contents\n")
            self.assertEqual(
                subprocess.check_output(["git", "show", "agent-branch:README.md"], cwd=repo),
                b"agent change\n",
            )
            self.assertEqual(
                subprocess.check_output(["git", "show", "HEAD:README.md"], cwd=repo),
                b"only committed contents\n",
            )
            self.assertIn(url, model.requests[0]["tools"][-1]["function"]["description"])
            self.assertNotIn("PRIVATE KEY", json.dumps(model.requests))
            self.assertNotIn("repository", [t["function"]["name"] for t in model.requests[0]["tools"]])
            def profiles():
                return list(Path("/dev/shm").glob(f"zentrale-goose-{server.pid}-*"))
            self.assertFalse(profiles())
            with self.assertRaises(ValueError):
                pool_members(["spare"])
            pool_members(["worker"])
            source = self.api("poolConfiguration", id="pool")["poolConfiguration"]["yaml"]
            authored = "# Worker pool\n" + source
            self.api("savePool", input=dict(ownerId="initial-admin", id="pool", keyId=gateway["id"], yaml=authored))
            self.assertEqual(self.api("poolConfiguration", id="pool")["poolConfiguration"],
                             {"keyId": gateway["id"], "yaml": authored})
            overridden = self.api("testPool", id="pool")["testPool"]["machines"][0]
            self.assertFalse(overridden["connected"])
            self.api("savePool", input=dict(ownerId="initial-admin", id="pool", keyId=key["id"], yaml=authored))
            self.assertTrue(self.api("testPool", id="pool")["testPool"]["machines"][0]["worker"])
            with self.assertRaises(ValueError):
                self.api("savePool", input=dict(ownerId="initial-admin", id="pool", yaml="name: ["))
            self.assertEqual(self.api("poolConfiguration", id="pool")["poolConfiguration"]["yaml"], authored)
            self.api("savePool", input=dict(ownerId="initial-admin", id="pool", keyId=None, yaml=authored))
            inline = f"""name: Inline pool
known_hosts: |
  {line}
machines:
  - id: worker
    name: Worker
    host: {HOST}
    port: {endpoint}
    user: {user}
    properties: [GPU]
"""
            self.api("savePool", input=dict(ownerId="initial-admin", id="inline", keyId=key["id"], yaml=inline))
            self.assertTrue(self.api("testPool", id="inline")["testPool"]["machines"][0]["worker"])
            self.assertEqual(self.api("poolConfiguration", id="inline")["poolConfiguration"]["yaml"], inline)
            self.api("deleteResource", kind="pool", id="inline")
            # Opening the YAML editor adopts an already authorized login.
            migrated = self.api("machineConfiguration", personal=True)["machineConfiguration"]
            self.assertIn(line.split()[1], migrated["yaml"])
            self.assertNotIn("keyId", migrated["yaml"])
            clients = {entry["id"]: entry["sshKeys"] for entry in migrated["keys"]}
            self.assertEqual(clients["worker"]["postQuantum"], key["publicKey"])
            self.assertEqual(clients["gateway"]["postQuantum"], gateway["publicKey"])
            self.assertTrue(self.api("testMachine", id="worker")["testMachine"]["connected"])
            if os.environ.get("ZENTRALE_TEST_BROWSER"):
                pool_members(["worker", "spare"])
                (root/"slow-pool").touch()
                try:
                    subprocess.run(["node", "frontend/scripts/repository.mjs", self.base, chat],
                                   check=True, timeout=90)
                finally:
                    (root/"slow-pool").unlink()
            self.api("deleteResource", kind="machine", id="spare")
            # Only the shell instruction needs the selected worker.
            plain = self.api("createConversation", requireVpn=True)["createConversation"]["id"]
            placement = dict(id=plain, target="machine:worker")
            with self.assertRaises(ValueError):
                self.api("setConversationTarget", **placement)
            self.api("setConversationVPN", id=plain, required=False)
            self.api("setConversationTarget", **placement)
            self.assertEqual(self.api("placement", id=plain)["agent"]["preferredTarget"], "machine:worker")
            def workspaces():
                return [item for item in self.api("agentWorkspaces")["agentWorkspaces"]
                        if item["chat"] == plain]
            def wait_state(state, requests=0):
                for _ in range(150):
                    agent = self.api("conversation", id=plain)["conversation"]["agent"]
                    if agent["status"] == state and len(model.requests) >= requests:
                        return
                    time.sleep(.1)
                self.fail((state, agent))
            marker.unlink()
            before = len(model.requests)
            (root/"offline").touch()
            self.api("submitInput", id="plain", agentId=plain, mode="steer", text="Plain chat")
            wait_state("idle", before + 1)
            self.assertFalse(marker.exists())
            self.assertEqual(workspaces(), [])
            self.assertEqual([t["function"]["name"] for t in model.requests[-1]["tools"]],
                             ["deliver_file", "web_search", "web_fetch", "run_shell"])
            self.api("submitInput", id="shell", agentId=plain, mode="steer", text="VM shell")
            wait_state("idle", before + 3)
            failed = model.requests[-1]["messages"][-1]
            self.assertEqual(failed["tool_call_id"], "shell-probe")
            error = json.loads(failed["content"])["error"]
            messages = self.api("conversation", id=plain)["conversation"]["messages"]
            activity, = [a for m in messages for a in m.get("activities", []) if a["name"] == "run_shell"]
            self.assertEqual(json.loads(activity["arguments"]), {"command": "printf %s workspace-marker"})
            self.assertEqual(activity["content"], error)
            self.assertEqual(len((root/"offline").read_text().splitlines()), 1)
            (root/"offline").unlink()
            self.api("submitInput", id="shell-online", agentId=plain, mode="steer", text="VM shell")
            wait_state("idle", before + 5)
            output = json.loads(model.requests[-1]["messages"][-1]["content"])
            self.assertEqual(output, {"output": "workspace-marker", "exitCode": 0, "truncated": False})
            before_archive = len(model.requests)
            self.api("submitInput", id="archive", agentId=plain, mode="steer", text="Deliver workspace archive")
            wait_state("idle", before_archive + 5)
            self.assertIn("error", json.loads(model.requests[-1]["messages"][-1]["content"]))
            view = self.api("conversation", id=plain)["conversation"]
            attachment, = [file for message in view["messages"] for file in message.get("attachments", [])]
            self.assertEqual(attachment["name"], "bundle.zip")
            self.assertEqual(attachment["mimeType"], "application/zip")
            with self.http.open(self.base + f"/attachments/{plain}/{attachment['id']}?download=1", timeout=5) as response:
                with zipfile.ZipFile(io.BytesIO(response.read())) as archive:
                    self.assertEqual(archive.read("bytes.bin"), bytes(range(256)))
            payloads = [bytes(range(256)) * 1024 + b"\x00last", b"\x00other"]
            for index, content in enumerate(payloads):
                name = urllib.parse.quote("Prüfdatei #1.bin")
                request = urllib.request.Request(
                    self.base + f"/attachments/{plain}/binary-{index}?name={name}",
                    content,
                    {"Origin": self.base, "Content-Type": "application/octet-stream"},
                )
                with self.http.open(request, timeout=5) as response:
                    self.assertEqual(json.load(response)["size"], len(content))
            before_uploads = len(model.requests)
            staging = set(Path("/dev/shm").glob("zentrale-inputs-*"))
            self.api("submitInput", id="uploaded-binary", agentId=plain, mode="steer",
                     text="Read binary uploads", attachmentIds=["binary-0", "binary-1"])
            wait_state("idle", before_uploads + 2)
            output = json.loads(model.requests[-1]["messages"][-1]["content"])
            self.assertEqual(output["exitCode"], 0, output)
            self.assertEqual(
                output["output"].split(),
                [item for content in payloads for item in (hashlib.sha256(content).hexdigest(), "-")],
            )
            self.assertFalse(set(Path("/dev/shm").glob("zentrale-inputs-*")) - staging)
            tracked, = workspaces()
            self.assertEqual(tracked["machine"], "Worker")
            measured = self.api("workspaceSizes", member=tracked["member"])["workspaceSizes"]
            self.assertEqual(len(measured), 2)
            self.assertEqual(measured[tracked["id"]], 65536)
            self.assertEqual(self.api("workspaceUsage", id=tracked["id"])["workspaceUsage"]["bytes"], 65536)
            self.assertFalse(self.api("clearWorkspace", id=tracked["id"])["clearWorkspace"]["exists"])
            self.assertEqual(self.api("workspaceUsage", id=tracked["id"])["workspaceUsage"]["bytes"], 0)
            self.assertFalse(profiles())
            # Disconnect the test worker while the provider is deliberately
            # silent. A pidfd targets only our own live fixture process.
            before_interrupt = len(model.requests)
            self.api("submitInput", id="interrupt", agentId=plain, mode="steer", text="Worker interrupted")
            self.assertTrue(model.waiting.wait(timeout=12))
            fd = os.pidfd_open(int(marker.read_text()))
            try:
                self.assertEqual(len(profiles()), 1)
                self.assertFalse(list(Path("/dev/shm").glob(f"zentrale-goose-{marker.read_text().strip()}-*")))
                signal.pidfd_send_signal(fd, signal.SIGTERM)
            finally:
                os.close(fd)
            model.release.set()
            self.assertTrue(model.ended.wait(timeout=5))
            wait_state("idle", before_interrupt + 2)
            self.assertEqual(len(model.requests), before_interrupt + 2)
            self.assertEqual(
                self.api("conversation", id=plain)["conversation"]["messages"][0]["content"],
                "Shell completed",
            )
            self.assertFalse(profiles())
            model.waiting.clear()
            model.release.clear()
            self.api("submitInput", id="revoke", agentId=plain, mode="steer", text="Wait for revocation")
            self.assertTrue(model.waiting.wait(timeout=12))
            self.assertEqual(len(profiles()), 1)
            self.api("trustHostKey", personal=True, publicKey=line, trust="distrust")
            wait_state("error")
            model.release.set()
            for _ in range(100):
                if not profiles():
                    break
                time.sleep(.05)
            self.assertFalse(profiles())
            self.api("trustHostKey", personal=True, publicKey=line, trust="trust")
            (root/"cleanup-attempt").unlink()
            (root/"cleared").unlink()
            (root/"cleanup-offline").touch()
            self.api("deleteConversation", id=plain, stop=True)
            for _ in range(100):
                if (root/"cleanup-attempt").exists():
                    break
                time.sleep(.05)
            self.assertTrue((root/"cleanup-attempt").exists())
            self.assertFalse((root/"cleared").exists())
            self.assertTrue(workspaces()[0]["retired"])
            (root/"cleanup-offline").unlink()
            for _ in range(200):
                if not workspaces():
                    break
                time.sleep(.05)
            self.assertFalse(workspaces())
            self.assertTrue((root/"cleared").exists())
            with self.assertRaises(ValueError):
                self.api("deleteSSHKey", personal=True, id=key["id"])
            # Deleting a selected pool pauses the running turn and retains its disk.
            (root/"cleared").unlink()
            plain = chat
            tracked, = workspaces()
            model.waiting.clear()
            model.release.clear()
            model.ended.clear()
            self.api("submitInput", id="delete-pool-active", agentId=chat, mode="steer",
                     text="Wait for revocation")
            self.assertTrue(model.waiting.wait(timeout=12))
            self.api("submitInput", id="delete-pool-queued", agentId=chat, mode="queue",
                     text="Keep this instruction queued")
            self.api("deleteResource", kind="pool", id="pool")
            wait_state("stopped")
            self.assertEqual(self.api("placement", id=chat)["agent"]["preferredTarget"], "")
            model.release.set()
            self.assertTrue(model.ended.wait(timeout=5))
            for _ in range(100):
                if not profiles():
                    break
                time.sleep(.05)
            self.assertFalse(profiles())
            stopped = self.api("conversation", id=chat)["conversation"]
            self.assertEqual(stopped["agent"]["status"], "stopped")
            self.assertEqual({entry["id"]: entry["status"] for entry in stopped["agentInputs"]},
                             {"delete-pool-active": "paused", "delete-pool-queued": "paused"})
            self.assertEqual(workspaces(), [tracked])
            self.assertEqual(self.api("workspaceUsage", id=tracked["id"])["workspaceUsage"]["bytes"], 65536)
            for kind, name in [("machine","worker"), ("machine","gateway")]:
                self.api("deleteResource", kind=kind, id=name)
            self.api("deleteSSHKey", personal=True, id=key["id"])
            before_unplaced = len(model.requests)
            plain = self.api("createConversation", target="")["createConversation"]["id"]
            self.api("submitInput", id="unplaced", agentId=plain, mode="steer", text="Plain chat")
            wait_state("idle", before_unplaced + 1)
            self.assertEqual([t["function"]["name"] for t in model.requests[-1]["tools"]],
                             ["deliver_file", "web_search", "web_fetch"])
            self.assertEqual(workspaces(), [])
            empty = self.api("machineConfiguration", personal=True)["machineConfiguration"]
            yaml = f"""# Test both kinds of login
machines:
  - id: worker
    user: {user}
    host: {HOST}
    port: {endpoint}
    properties: [GPU]
    jumps: [jump]
    known_hosts: |
      {line}
  - id: jump
    user: {user}
    host: {HOST}
    port: {endpoint}
    jump_host_only: true
    known_hosts: |
      {line}
"""
            def save(doc, revision, **options):
                return self.api("saveMachineConfiguration", personal=True,
                                yaml=doc, revision=revision, **options)["saveMachineConfiguration"]
            config = save(yaml, empty["revision"])
            self.assertNotIn("PRIVATE KEY", json.dumps(config))
            pair = {entry["id"]: entry["sshKeys"] for entry in config["keys"]}
            self.assertTrue(pair["worker"]["postQuantum"].startswith("ssh-mldsa44-ed25519 "))
            self.assertTrue(pair["worker"]["compatible"].startswith("ecdsa-sha2-nistp521 "))
            self.assertNotEqual(pair["worker"], pair["jump"])
            for bad in [yaml.replace("[jump]", "[missing]"), yaml.replace("id: jump", "id: worker"),
                        yaml.replace("port:", "key_id:"), yaml.replace(line, "broken"),
                        yaml.replace("true", '"true"')]:
                with self.assertRaises(ValueError):
                    save(bad, config["revision"])
            with self.assertRaises(ValueError):
                save("machines: []", empty["revision"])
            kept = self.api("machineConfiguration", personal=True)["machineConfiguration"]
            self.assertEqual(kept["yaml"], yaml)
            self.assertEqual({e["id"]: e["sshKeys"] for e in kept["keys"]}, pair)
            self.assertEqual(self.api("machineConfiguration", personal=False)["machineConfiguration"]["keys"], [])
            jump = 'restrict,port-forwarding,command="/bin/false" ' + pair["jump"]["postQuantum"] + "\n"
            for variant in ["compatible", "postQuantum"]:
                (root/"keys").write_text(jump + f'restrict,command="{worker}" ' + pair["worker"][variant] + "\n")
                self.assertTrue(self.api("testMachine", id="worker")["testMachine"]["connected"])
            # The recreated worker can log in, but cannot take over the old disk.
            with self.assertRaises(ValueError):
                self.api("workspaceUsage", id=tracked["id"])
            pool_doc = "id: shared\nname: Shared\nmember_ids: [worker]\nknown_hosts: |\n  " + line + "\n"
            with self.assertRaises(ValueError):
                self.api("savePoolConfiguration", personal=False, yaml=pool_doc)
            saved = self.api("savePoolConfiguration", personal=True, yaml=pool_doc)["savePoolConfiguration"]
            pool_pair = saved["keys"][0]["sshKeys"]
            self.assertNotEqual(pool_pair, pair["worker"])
            self.assertFalse(self.api("testPool", id="shared")["testPool"]["machines"][0]["connected"])
            (root/"keys").write_text(jump + f'restrict,command="{worker}" ' + pool_pair["compatible"] + "\n")
            self.assertTrue(self.api("testPool", id="shared")["testPool"]["machines"][0]["worker"])
            for target in ["pool:shared", "machine:worker"]:
                self.api("setConversationTarget", id=plain, target=target)
                with self.assertRaises(ValueError):
                    save(yaml.replace(f"port: {endpoint}", f"port: {spare}", 1), config["revision"])
            self.api("setConversationTarget", id=plain, target="")
            with self.assertRaises(ValueError):
                save("machines: []", config["revision"])
            inline = (f"id: shared\nname: Shared\nknown_hosts: |\n  @cert-authority *.test "
                      + (root / "host.pub").read_text().strip() + "\n" + yaml[yaml.index("machines:"):yaml.index("  - id: jump")])
            updated = self.api("savePoolConfiguration", personal=True, id="shared",
                               yaml=inline, revision=saved["revision"])["savePoolConfiguration"]
            self.assertEqual(updated["keys"][0]["sshKeys"], pool_pair)
            self.assertTrue(self.api("testPool", id="shared")["testPool"]["machines"][0]["worker"])
            self.api("deleteResource", kind="pool", id="shared")
            pending = save("machines: []", config["revision"])
            self.assertEqual(pending["remove"], ["jump", "worker"])
            self.assertEqual(self.api("machineConfiguration", personal=True)["machineConfiguration"]["yaml"], yaml)
            cleared = save("machines: []", config["revision"], confirmRemoval=pending["remove"])
            self.assertEqual(cleared["keys"], [])
            self.assertNotEqual(save(yaml, cleared["revision"])["keys"], config["keys"])


if __name__ == "__main__":
    unittest.main()
