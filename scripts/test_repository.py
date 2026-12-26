"""Loopback integration with disposable OpenSSH identities and a real Git tree."""
import base64
import contextlib
import hashlib
import http.cookiejar
import http.server
import json
import os
from pathlib import Path
import pwd
import shlex
import signal
import socket
import socketserver
import sys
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
        interruption = ("Wait for revocation", "Worker interrupted")
        latest_input = next(
            (m["content"] for m in reversed(request["messages"]) if m["role"] == "user"), None
        )
        if msg.get("tool_call_id") == "shell-probe" and latest_input in interruption:
            self.server.waiting.set()
            self.server.release.wait(timeout=20)
            self.server.ended.set()
            return
        if msg.get("content") in ("VM shell", *interruption):
            fn = dict(name="run_shell", arguments=json.dumps(dict(command="printf %s workspace-marker")))
            delta, reason = {"tool_calls":[dict(index=0, type="function", id="shell-probe", function=fn)]}, "tool_calls"
        elif msg.get("tool_call_id") == "shell-probe":
            delta, reason = {"content": "Shell completed"}, "stop"
        elif msg.get("content") == "Plain chat":
            delta, reason = {"content": "Remote answer"}, "stop"
        elif msg["role"] == "tool" and msg["tool_call_id"] == "call-1":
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


def editor_fixture(prefix):
    socket_path = Path("/dev/shm/zentrale-editor-" + prefix.rsplit("/", 1)[1])
    socket_path.mkdir(mode=0o700)
    class Request(socketserver.StreamRequestHandler):
        def handle(self):
            path = self.rfile.readline().split()[1].decode()
            headers = {}
            while line := self.rfile.readline().strip():
                name, value = line.split(b":", 1)
                headers[name.lower()] = value.strip()
            assert b"cookie" not in headers and b"authorization" not in headers
            body = b"editor transport fixture" if path == prefix + "/version" else b""
            self.wfile.write(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: "
                             + str(len(body)).encode() + b"\r\n\r\n" + body)

    def stop(*_):
        raise SystemExit(0)

    signal.signal(signal.SIGHUP, stop)
    signal.signal(signal.SIGTERM, stop)
    try:
        with socketserver.UnixStreamServer(str(socket_path / "browser"), Request) as listener:
            print("ZENTRALE_EDITOR_READY", flush=True)
            listener.serve_forever()
    finally:
        (socket_path / "browser").unlink(missing_ok=True)
        socket_path.rmdir()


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
            self.assertEqual(self.api("webSettings")["webSettings"], {"provider": "duckduckgo", "keySet": False})
            for provider in ("brave", "parallel", "tinfoil"):
                with self.assertRaises(ValueError):
                    self.api("saveWebSettings", provider=provider)
                self.assertEqual(
                    self.api("saveWebSettings", provider=provider, key="only-a-fixture")["saveWebSettings"],
                    {"provider": provider, "keySet": True},
                )
                self.assertTrue(self.api("saveWebSettings", provider=provider)["saveWebSettings"]["keySet"])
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
                           host=HOST, port=endpoint, keyId=key["id"], sandbox="auto", properties=["GPU"], workspaceRoot="~/work")
            self.api("saveMachine", input=machine)
            self.assertFalse(self.api("testMachine", id="worker")["testMachine"]["connected"])
            # A forced SSH command stands in for the installed worker path.
            worker = root / "machine"
            binary = Path(os.environ.get("ZENTRALE_BINARY", "target/debug/zentrale")).resolve()
            goose = Path(os.environ.get("ZENTRALE_GOOSE_BINARY", "/opt/zentrale/worker/goose")).resolve()
            marker = root / "worker.pid"
            terminal = Path("backend/remote/scripts/terminal.py").resolve()
            launch = base64.b64encode(b"exec /bin/bash --noprofile --norc -i").decode()
            script = shlex.quote(str(Path(__file__).resolve()))
            worker.write_text(f"""#!/bin/sh
export ZENTRALE_GOOSE_BINARY={shlex.quote(str(goose))}
case "$SSH_ORIGINAL_COMMAND" in
"exec /bin/sh -c "*" sh check "*" gpu"|"exec /bin/sh -c "*" sh preflight "*" gpu") exec {shlex.quote(str(binary))} -check-goose ;;
"exec /bin/sh -c "*" sh serve "*" gpu")
  echo $$ > {marker}
  test ! -f {root}/offline || exit 1
  export ZENTRALE_SANDBOX=microvm
  exec {shlex.quote(str(binary))} -goose-worker-v1 ;;
"exec /bin/sh -c "*" sh terminal "*" gpu")
  cd {shlex.quote(str(root))}
  exec /usr/bin/python3 -BsE {shlex.quote(str(terminal))} {launch} --protocol ;;
*" sh editor "*)
  prefix=${{SSH_ORIGINAL_COMMAND##* }}
  prefix=${{prefix#\\'}}
  prefix=${{prefix%\\'}}
  exec /usr/bin/python3 -BsE {script} --editor "$prefix" ;;
"exec /bin/sh -c "*" sh usage "*" cpu")
  test -f {root}/cleared && printf '%s\n' '{{"bytes":0,"exists":false}}' && exit 0
  printf '%s\n' '{{"bytes":65536,"exists":true}}' ;;
"exec /bin/sh -c "*" sh clear "*" cpu")
  : > {root}/cleared
  printf '%s\n' '{{"bytes":0,"exists":false}}' ;;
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
            self.assertTrue(checked["goose"] and checked["preflight"])
            self.assertFalse(checked["gpuVerified"])
            self.api("setConversationTarget", id=chat, target="pool:pool")
            result = inspect("read", path="README.md")
            self.assertEqual(result["content"], "only committed contents\n")
            self.assertTrue(result["remote"])
            self.assertIn("README.md", inspect("search", query="committed")["content"])
            self.assertEqual(inspect("search", query="'; echo injected; #")["content"], "")
            # Add an unavailable member in the slot a fresh hash would choose.
            # The existing chat must still read from its original worker.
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
            self.assertTrue(inspect("read", path="README.md")["remote"])
            pool_members(["worker"])
            self.api("deleteResource", kind="machine", id="spare")
            self.assertFalse(marker.exists())
            self.api("setConversationTarget", id=chat, target="pool:pool", remoteGoose=True)
            with self.assertRaises(ValueError):
                self.api("setConversationVPN", id=chat, required=True)
            self.api("submitInput", id="inspect", agentId=chat, mode="steer", text="Read README")
            for _ in range(120):
                status = self.api("conversation",id=chat)["conversation"]["agent"]
                if status.get("error"): self.fail(status["error"])
                if len(model.requests) >= 3 and self.api("conversation",id=chat)["conversation"]["agent"]["status"]=="idle":
                    break
                time.sleep(.1)
            self.assertEqual(len(model.requests), 3)
            self.assertEqual(self.api("agentWorkspaces")["agentWorkspaces"], [])
            self.assertFalse(marker.exists())
            def profiles():
                return list(Path("/dev/shm").glob("zentrale-goose-" + marker.read_text().strip() + "-*"))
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
            # Only the shell instruction needs the selected worker.
            plain = self.api("createConversation", requireVpn=True)["createConversation"]["id"]
            placement = dict(id=plain, target="machine:worker", remoteGoose=True)
            with self.assertRaises(ValueError):
                self.api("setConversationTarget", **placement)
            self.api("setConversationVPN", id=plain, required=False)
            self.api("setConversationTarget", **placement)
            self.assertTrue(self.api("placement", id=plain)["agent"]["remoteGoose"])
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
            (root/"offline").touch()
            self.api("submitInput", id="plain", agentId=plain, mode="steer", text="Plain chat")
            wait_state("idle", 4)
            self.assertFalse(marker.exists())
            self.assertEqual(workspaces(), [])
            self.assertEqual([t["function"]["name"] for t in model.requests[-1]["tools"]], ["deliver_file", "web_search", "run_shell"])
            self.api("submitInput", id="shell", agentId=plain, mode="steer", text="VM shell")
            for _ in range(150):
                view = self.api("conversation", id=plain)["conversation"]["agent"]
                if "erneut" in view.get("error", ""):
                    break
                time.sleep(.1)
            else:
                self.fail("worker retry was not reported")
            self.assertEqual(len(model.requests), 5)
            (root/"offline").unlink()
            wait_state("idle", 6)
            output = json.loads(model.requests[-1]["messages"][-1]["content"])
            self.assertEqual(output, {"output": "workspace-marker", "exitCode": 0, "truncated": False})
            tracked, = workspaces()
            self.assertEqual(tracked["machine"], "Worker")
            self.assertEqual(self.api("workspaceUsage", id=tracked["id"])["workspaceUsage"]["bytes"], 65536)
            self.assertFalse(self.api("clearWorkspace", id=tracked["id"])["clearWorkspace"]["exists"])
            self.assertEqual(self.api("workspaceUsage", id=tracked["id"])["workspaceUsage"]["bytes"], 0)
            self.assertFalse(profiles())
            # Disconnect the test worker while the provider is deliberately
            # silent. A pidfd targets only our own live fixture process.
            self.api("submitInput", id="interrupt", agentId=plain, mode="steer", text="Worker interrupted")
            self.assertTrue(model.waiting.wait(timeout=12))
            fd = os.pidfd_open(int(marker.read_text()))
            try:
                self.assertEqual(len(profiles()), 1)
                signal.pidfd_send_signal(fd, signal.SIGTERM)
            finally:
                os.close(fd)
            wait_state("error")
            self.assertFalse(profiles())
            model.release.set()
            self.assertTrue(model.ended.wait(timeout=5))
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
            self.api("deleteConversation", id=plain, stop=True)
            with self.assertRaises(ValueError):
                inspect("list")
            with self.assertRaises(ValueError):
                self.api("deleteSSHKey", personal=True, id=key["id"])
            self.api("setConversationTarget", id=chat, target="")
            for kind, name in [("pool","pool"), ("machine","worker"), ("machine","gateway")]:
                self.api("deleteResource", kind=kind, id=name)
            self.api("deleteSSHKey", personal=True, id=key["id"])


if __name__ == "__main__":
    if sys.argv[1:2] == ["--editor"]:
        editor_fixture(sys.argv[2])
    else:
        unittest.main()
