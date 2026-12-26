"""Loopback integration with disposable OpenSSH identities and a real Git tree."""
import contextlib
import http.cookiejar
import http.server
import json
import os
from pathlib import Path
import pwd
import socket
import subprocess
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request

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
        if msg["role"] == "tool" and msg["tool_call_id"] == "call-1":
            query = dict(source=1, operation="propose", patch=(
                "diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n"
                "@@ -1 +1 @@\n-only committed contents\n+proposed change\n"))
            fn = dict(name="repository", arguments=json.dumps(query))
            delta = {"tool_calls": [dict(index=0, type="function", id="call-2", function=fn)]}
            reason = "tool_calls"
        elif msg["role"] == "tool":
            delta = {"content": "finished"}
            reason = "stop"
        else:
            query = dict(source=1, operation="read", path="README.md")
            fn = dict(name="repository", arguments=json.dumps(query))
            delta = {"tool_calls": [dict(index=0, type="function", id="call-1", function=fn)]}
            reason = "tool_calls"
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
            (repo / "link").symlink_to("/etc/passwd")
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
PermitOpen {HOST}:{endpoint}
AllowAgentForwarding no
AllowStreamLocalForwarding no
AllowUsers {user}
SshdSessionPath {ssh}/sshd-session
SshdAuthPath {ssh}/sshd-auth
LogLevel ERROR
""")
            daemon = stack.enter_context(process(ssh/"sshd", "-D", "-e", "-f", root/"sshd_config"))
            model = stack.enter_context(http.server.HTTPServer((HOST, 0), Model))
            model.requests = []
            threading.Thread(target=model.serve_forever, daemon=True).start()
            stack.callback(model.shutdown)
            address = f"{HOST}:{port()}"
            self.base = "http://" + address
            self.http = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
            env = dict(PATH=os.environ["PATH"], ZENTRALE_SSH_KEYGEN=str(ssh/"ssh-keygen"),
                       ZENTRALE_SSH=str(ssh/"ssh"), ZENTRALE_MODEL="fixture",
                       ZENTRALE_CHAT_URL=f"http://{HOST}:{model.server_port}/v1/chat/completions")
            if "ZENTRALE_GOOSE_BINARY" in os.environ:
                env["ZENTRALE_GOOSE_BINARY"] = os.environ["ZENTRALE_GOOSE_BINARY"]
            stack.enter_context(process(os.environ.get("ZENTRALE_BINARY", "target/debug/zentrale"),
                "-addr", address, "-db", root / "test.db", "-frontend", "frontend/dist", env=env))
            for _ in range(100):
                try:
                    self.api("status")
                    break
                except urllib.error.URLError:
                    time.sleep(.05)
            self.assertIsNone(daemon.poll())
            self.api("setup", username="admin", password="ci-only-test-password",
                     identity=dict(name="Fixture", email="test@example.test"))
            chat = self.api("createConversation", requireVpn=False)["createConversation"]["id"]
            agent = self.api("conversationKeys", id=chat)["conversationKeys"]["publicKey"]
            key = self.api("generateSSHKey", personal=True)["generateSSHKey"]
            self.assertNotEqual(key["publicKey"], agent)
            self.assertNotIn("PRIVATE KEY", json.dumps(key))
            # The chat identity may only access this particular Git repository.
            serve = root / "serve"
            serve.write_text(f"""#!/bin/sh
case "$SSH_ORIGINAL_COMMAND" in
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

            def inspect(op, **opts):
                return self.api("inspectRepository", id=chat, query=dict(source=1, operation=op, **opts))["inspectRepository"]

            with self.assertRaises(ValueError):
                inspect("list")
            self.api("trustHostKey", personal=True, publicKey=line, trust="trust")
            self.assertEqual(inspect("list")["content"].splitlines(), ["README.md", "link"])
            self.assertFalse(inspect("read", path="README.md")["remote"])
            self.assertEqual(inspect("read", path="link")["content"], "/etc/passwd")
            with self.assertRaises(ValueError):
                inspect("read", path="../keys")
            machine = dict(ownerId="initial-admin", id="worker", user=user, name="Worker",
                           host=HOST, port=endpoint, keyId=key["id"], sandbox="auto", workspaceRoot="~/work")
            self.api("saveMachine", input=machine)
            self.assertFalse(self.api("testMachine", id="worker")["testMachine"]["connected"])
            (root / "keys").write_text(git_key + "restrict " + key["publicKey"] + "\n")
            self.assertTrue(self.api("testMachine", id="worker")["testMachine"]["connected"])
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
            self.assertTrue(self.api("testPool", id="pool")["testPool"]["machines"][0]["connected"])
            self.api("setConversationTarget", id=chat, target="pool:pool")
            result = inspect("read", path="README.md")
            self.assertEqual(result["content"], "only committed contents\n")
            self.assertTrue(result["remote"])
            self.assertIn("README.md", inspect("search", query="committed")["content"])
            self.assertEqual(inspect("search", query="'; echo injected; #")["content"], "")
            self.api("submitInput", id="inspect", agentId=chat, mode="steer", text="Read README")
            for _ in range(120):
                status = self.api("conversation",id=chat)["conversation"]["agent"]
                if status.get("error"): self.fail(status["error"])
                if len(model.requests) >= 3 and self.api("conversation",id=chat)["conversation"]["agent"]["status"]=="idle":
                    break
                time.sleep(.1)
            self.assertEqual(len(model.requests), 3)
            self.assertNotIn(str(repo), json.dumps(model.requests))
            self.assertIn("repository", [t["function"]["name"] for t in model.requests[0]["tools"]])
            self.assertIn("only committed contents", model.requests[1]["messages"][-1]["content"])
            change, = self.api("repositoryChanges",id=chat)["repositoryChanges"]
            self.assertIn("+proposed change",change["patch"])
            self.assertFalse(change["writable"])
            def publish():
                return self.api("publishRepositoryChange",id=chat,url=url,branch=change["branch"],
                                change=change["id"],message="Reviewed")["publishRepositoryChange"]
            with self.assertRaises(ValueError):
                publish()
            self.api("setConversationRepository",id=chat,url=url,writable=True)
            if os.environ.get("ZENTRALE_TEST_BROWSER"):
                branch = change["branch"]
                subprocess.run(["node", "frontend/scripts/repository.mjs", self.base, chat, branch],
                               check=True, timeout=90)
            else:
                branch=publish()["branch"]
            self.assertEqual(branch,change["branch"])
            def show(revision):
                return subprocess.check_output(["git","show",revision+":README.md"],cwd=repo)
            self.assertEqual(show(branch),b"proposed change\n")
            self.assertEqual(show("HEAD"),b"only committed contents\n")
            subprocess.run(["git", "-c", "user.name=fixture", "-c", "user.email=ci@example.test",
                            "commit", "-qam", "changed"], cwd=repo, check=True)
            with self.assertRaisesRegex(ValueError,"Quelle hat sich"):
                publish()
            self.api("trustHostKey", personal=True, publicKey=line, trust="distrust")
            with self.assertRaises(ValueError):
                inspect("list")
            with self.assertRaises(ValueError):
                self.api("deleteSSHKey", personal=True, id=key["id"])
            self.api("setConversationTarget", id=chat, target="")
            for kind, name in [("pool","pool"), ("machine","worker"), ("machine","gateway")]:
                self.api("deleteResource", kind=kind, id=name)
            self.api("deleteSSHKey", personal=True, id=key["id"])


if __name__ == "__main__":
    unittest.main()
