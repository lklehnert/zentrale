"""Exercise the stock Codex App Server against a disposable executor workspace."""

import argparse
import contextlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import queue
import secrets
import shutil
import subprocess
import sys
import tempfile
import threading
import time


CODEX_VERSION = "0.174.0"
PATCH = "*** Begin Patch\n*** Update File: value.txt\n@@\n-before\n+after\n*** End Patch"
CHECK = "git diff --check -- value.txt && test \"$(cat value.txt)\" = after && printf 'pilot-test-ok\\n'"
REMEMBER = "pilot-resume-observation"
QUESTION_ID = "pilot_check"
QUESTION_ANSWER = "Run fixture check"


def command_call(command, step):
    return {"type": "function_call", "name": "exec_command", "call_id": f"pilot-{step}",
            "arguments": json.dumps({"cmd": command, "login": False})}


class MockResponses(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        if self.path != "/v1/responses":
            self.send_error(404)
            return
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        tools = list(data.get("tools", []))
        for entry in data.get("input", []):
            if entry.get("type") == "additional_tools":
                tools.extend(entry.get("tools", []))
        self.server.patch_tool = next((t for t in tools if t.get("name") == "apply_patch"), self.server.patch_tool)
        step = self.server.step
        self.server.step += 1
        if step == 0:
            item = command_call("cat value.txt", step)
        elif step == 1:
            item = {"type": "function_call", "name": "request_user_input", "call_id": "pilot-question",
                    "arguments": json.dumps({"questions": [{
                        "id": QUESTION_ID, "header": "Fixture",
                        "question": "Which check should I run?", "options": [
                            {"label": QUESTION_ANSWER, "description": "Verify the edited fixture."},
                            {"label": "Skip", "description": "Skip the fixture check."},
                        ],
                    }]})}
        elif step == 2:
            answer = next((entry for entry in data["input"] if entry.get("type") == "function_call_output"
                           and entry.get("call_id") == "pilot-question"), None)
            if answer is None or QUESTION_ANSWER not in json.dumps(answer):
                self.send_error(400, "Codex did not receive the forwarded user answer")
                return
            tool = self.server.patch_tool
            if tool is None:
                self.send_error(400, "the mock model has no native apply_patch tool")
                return
            item = {"type": "custom_tool_call", "name": "apply_patch", "call_id": "pilot-edit", "input": PATCH}
            if tool["type"] == "function":
                item.update(type="function_call", arguments=json.dumps({"patch": item.pop("input")}))
        elif step in (3, 5):
            if step == 5 and REMEMBER not in json.dumps(data["input"]):
                self.send_error(400, "resumed model context is missing the previous user instruction")
                return
            item = command_call(CHECK, step)
        else:
            item = {"type": "message", "role": "assistant", "id": f"msg-{step}",
                    "content": [{"type": "output_text", "text": "Pilot done."}]}
        response = {"id": f"resp-{step}"}
        events = [{"type": "response.created", "response": response},
                  {"type": "response.output_item.done", "item": item},
                  {"type": "response.completed", "response": {**response, "usage": {
                      "input_tokens": 30, "input_tokens_details": {"cached_tokens": 0},
                      "output_tokens": 10, "total_tokens": 40}}}]
        payload = "".join(f"data: {json.dumps(event)}\n\n" for event in events).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


@contextlib.contextmanager
def responses_server():
    with ThreadingHTTPServer(("127.0.0.1", 0), MockResponses) as server:
        server.step = 0
        server.patch_tool = None
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/v1"
        finally:
            server.shutdown()
            worker.join()


class AppServer:
    def __init__(self, process, answer_questions):
        self.process = process
        self.answer_questions = answer_questions
        self.messages = queue.Queue()
        self.next_id = 0
        self.thread_id = None
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        try:
            for line in self.process.stdout:
                self.messages.put(json.loads(line))
        except ValueError as error:
            self.messages.put(error)
        finally:
            self.messages.put(EOFError("Codex App Server closed stdout"))

    def send(self, message):
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()

    def receive(self, deadline):
        while True:
            try:
                message = self.messages.get(timeout=max(0, deadline - time.monotonic()))
            except queue.Empty as error:
                raise TimeoutError("Codex App Server did not finish in time") from error
            if isinstance(message, Exception):
                raise message
            if "id" not in message or "method" not in message:
                return message
            params = message.get("params", {})
            if (message["method"] != "item/tool/requestUserInput" or self.answer_questions is None
                    or params.get("threadId") != self.thread_id):
                raise RuntimeError(f"Unexpected server request: {message['method']}")
            answers = self.answer_questions(params["questions"])
            self.send({"id": message["id"], "result": {"answers": answers}})

    def call(self, method, params):
        self.next_id += 1
        self.send({"id": self.next_id, "method": method, "params": params})
        deadline = time.monotonic() + 180
        while True:
            message = self.receive(deadline)
            if message.get("id") == self.next_id:
                if "error" in message:
                    raise RuntimeError(f"{method}: {message['error']['message']}")
                return message["result"]

    def turn(self, thread_id, prompt, sandbox_policy):
        self.thread_id = thread_id
        result = self.call("turn/start", {"threadId": thread_id, "input": [{"type": "text", "text": prompt}],
                                          "sandboxPolicy": sandbox_policy})
        turn_id = result["turn"]["id"]
        items = []
        usage = None
        deadline = time.monotonic() + 240
        while True:
            message = self.receive(deadline)
            params = message.get("params", {})
            if params.get("turnId") == turn_id:
                if message.get("method") == "item/completed":
                    items.append(params["item"])
                elif message.get("method") == "thread/tokenUsage/updated":
                    usage = params["tokenUsage"]["total"]
            if message.get("method") == "turn/completed" and params["turn"]["id"] == turn_id:
                if params["turn"]["status"] != "completed":
                    raise RuntimeError(f"Pilot turn ended: {params['turn']}")
                if usage is not None:
                    print(f"Thread usage: {usage.get('inputTokens')} input tokens, "
                          f"{usage.get('cachedInputTokens')} cached", flush=True)
                return items


@contextlib.contextmanager
def app_server(binary, root, env, answer_questions=None):
    with (root / "app-server.stderr").open("w+") as diagnostics:
        process = subprocess.Popen([binary, "app-server"], env=env, cwd=root, text=True,
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=diagnostics)
        try:
            server = AppServer(process, answer_questions)
            server.call("initialize", {"clientInfo": {"name": "zentrale-codex-pilot", "version": "0.1"},
                                       "capabilities": {"experimentalApi": True}})
            server.send({"method": "initialized"})
            yield server
        except Exception:
            diagnostics.seek(0, os.SEEK_END)
            diagnostics.seek(max(0, diagnostics.tell() - 3000))
            print(diagnostics.read(), file=sys.stderr)
            raise
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            process.stdout.close()


def verify(items, changed):
    outputs = [
        item.get("aggregatedOutput") or ""
        for item in items
        if item["type"] == "commandExecution" and item["status"] == "completed" and item["exitCode"] == 0
    ]
    if not any("pilot-test-ok" in output.splitlines() for output in outputs):
        raise RuntimeError("Codex did not report a passing fixture check")
    patches = [item for item in items if item["type"] == "fileChange" and item["status"] == "completed"]
    if changed:
        if "before\n" not in outputs:
            raise RuntimeError("Codex did not read the initial fixture")
        if not any(Path(change["path"]).name == "value.txt" for patch in patches for change in patch["changes"]):
            raise RuntimeError("Codex did not report a successful patch to value.txt")
    elif patches:
        raise RuntimeError("Codex changed the fixture during the resumed verification")


def fixture_answer(questions):
    if [question["id"] for question in questions] != [QUESTION_ID]:
        raise RuntimeError("Expected the fixture question")
    print("Forwarded Codex's user question and returned the fixture answer.", flush=True)
    return {QUESTION_ID: {"answers": [QUESTION_ANSWER]}}


def openrouter_config(binary, env, home, model):
    # OpenRouter names the same OpenAI model with a provider prefix. Preserve
    # Codex's bundled tool capabilities for that model under the routed name.
    catalog_config = ""
    if model.startswith("openai/"):
        catalog = json.loads(subprocess.check_output([binary, "debug", "models", "--bundled"], env=env))
        original = model.removeprefix("openai/")
        selected = next((entry for entry in catalog["models"] if entry["slug"] == original), None)
        if selected is not None:
            path = home / "pilot-models.json"
            path.write_text(json.dumps({"models": [{**selected, "slug": model}]}))
            catalog_config = f'model_catalog_json = {json.dumps(str(path))}\n'
    headers = json.dumps(secrets.token_hex(16))
    return catalog_config, f'\nenv_key = "OPENROUTER_API_KEY"\nhttp_headers = {{ "x-session-id" = {headers} }}'


def run(options, model_url, root):
    binary = shutil.which(options.codex)
    if not binary:
        raise RuntimeError("Codex binary not found")
    home = root / "codex"
    home.mkdir()
    env = {"PATH": os.environ["PATH"], "HOME": str(root), "CODEX_HOME": str(home), "LANG": "C.UTF-8"}
    version = subprocess.check_output([binary, "--version"], env=env, text=True).strip()
    if version != f"codex-cli {CODEX_VERSION}":
        raise RuntimeError(f"Expected Codex {CODEX_VERSION}, got {version}")

    workspace = options.workspace or str(root / "workspace")
    executor = options.executor or [binary, "exec-server", "--listen", "stdio"]
    if not options.executor:
        Path(workspace).mkdir()
        (Path(workspace) / "value.txt").write_text("before\n")
        subprocess.run(["git", "init", "-q"], cwd=workspace, env=env, check=True)
        subprocess.run(["git", "add", "--", "value.txt"], cwd=workspace, env=env, check=True)

    catalog_config, auth = "", ""
    if options.openrouter_model:
        key = os.environ.get("OPENROUTER_API_KEY")
        if not key:
            raise RuntimeError("Set OPENROUTER_API_KEY in the pilot environment")
        catalog_config, auth = openrouter_config(binary, env, home, options.openrouter_model)
        env["OPENROUTER_API_KEY"] = key
    model = options.openrouter_model or "gpt-5.5"
    (home / "config.toml").write_text(f'''{catalog_config}model_provider = "pilot"
model = {json.dumps(model)}
model_reasoning_effort = "low"
approval_policy = "on-request"
approvals_reviewer = "auto_review"
check_for_update_on_startup = false
web_search = "disabled"
[model_providers.pilot]
name = "Pilot"
wire_api = "responses"
base_url = {json.dumps(model_url)}
supports_websockets = false{auth}
[features]
apps = false
code_mode = false
default_mode_request_user_input = true
[analytics]
enabled = false
[feedback]
enabled = false
[otel]
exporter = "none"
trace_exporter = "none"
metrics_exporter = "none"
''')
    # Explicitly remove the inference credential from the executor's environment.
    (home / "environments.toml").write_text(f'''default = "pilot"
include_local = false
[[environments]]
id = "pilot"
program = {json.dumps(executor[0])}
args = {json.dumps(executor[1:])}
cwd = {json.dumps(str(root) if options.executor else workspace)}
initialize_timeout_sec = 150
[environments.env]
OPENROUTER_API_KEY = ""
''')

    if options.executor:
        # The supplied executor must already enforce the isolated guest boundary.
        sandbox = {"type": "externalSandbox", "networkAccess": "restricted"}
    else:
        sandbox = {"type": "workspaceWrite", "networkAccess": False, "writableRoots": [workspace]}
    with app_server(binary, root, env, None if options.openrouter_model else fixture_answer) as server:
        info = server.call("environment/info", {"environmentId": "pilot"})
        if info["cwd"] != Path(workspace).as_uri():
            raise RuntimeError(f"Executor returned an unexpected workspace: {info['cwd']}")
        thread = server.call("thread/start", {"cwd": workspace,
                                             "environments": [{"environmentId": "pilot", "cwd": workspace}]})["thread"]
        items = server.turn(thread["id"], f"In this disposable fixture, read value.txt, change 'before' to 'after' "
                            f"using apply_patch, then run this check exactly: {CHECK}. Remember {REMEMBER}.", sandbox)
        verify(items, changed=True)
        print("Read, patched, and tested the executor workspace.", flush=True)
    with app_server(binary, root, env) as server:
        server.call("thread/resume", {"threadId": thread["id"], "excludeTurns": True})
        items = server.turn(thread["id"], f"Verify the existing change without editing. Run this check: {CHECK}.", sandbox)
        verify(items, changed=False)
        print("Resumed the same thread after restarting the App Server and verified the change.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--codex", default="codex")
    parser.add_argument("--openrouter-model", help="Use this model slug with OPENROUTER_API_KEY instead of the local stub")
    parser.add_argument("--workspace", help="Absolute path of the disposable checkout as seen by the executor")
    parser.add_argument("executor", nargs=argparse.REMAINDER, help="Trusted stdio executor command, preceded by --")
    options = parser.parse_args()
    if options.executor[:1] == ["--"]:
        options.executor.pop(0)
    if bool(options.executor) != bool(options.workspace) or (options.workspace and not Path(options.workspace).is_absolute()):
        parser.error("a custom executor requires --workspace with an absolute guest path")
    if options.openrouter_model and not options.executor:
        parser.error("live provider tests require a disposable managed-VM executor")
    provider = (contextlib.nullcontext("https://openrouter.ai/api/v1") if options.openrouter_model else responses_server())
    with tempfile.TemporaryDirectory(prefix="zentrale-codex-pilot-") as temp, provider as url:
        run(options, url, Path(temp))


if __name__ == "__main__":
    main()
