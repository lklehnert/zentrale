import { chooseCommand } from "./command-palette.mjs";
import { chromium, expect } from "@playwright/test";
import { randomUUID } from "node:crypto";
import { createServer } from "node:http";
import { spawn, execFileSync } from "node:child_process";
import {
  mkdtempSync,
  existsSync,
  rmSync,
  writeFileSync,
  readFileSync,
  readdirSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { once } from "node:events";
import { setTimeout as sleep } from "node:timers/promises";
import { gunzipSync } from "node:zlib";
import { pathToFileURL } from "node:url";

const [binary, assets] = process.argv.slice(2);
const work = mkdtempSync(join(tmpdir(), "zentrale-native-"));
const file = join(work, "db.sqlite");
const old = join(work, "old.sqlite");
execFileSync("python3", [
  "-c",
  [
    "import sqlite3,sys,pathlib",
    "db=sqlite3.connect(sys.argv[1])",
    'db.executescript(pathlib.Path("crates/server/tests/v1.sql").read_text())',
    'db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES (?,?,?,?)",("agent","imported","",sys.argv[2]))',
    'db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES (?,?,?,?)",("message","a","imported",sys.argv[3]))',
    'db.execute("INSERT INTO attachment_blobs(agent_id,project_id,id,metadata,bytes) VALUES (?,?,?,?,?)",("imported","","from-legacy",__import__("json").dumps(dict(id="from-legacy",agentId="imported",projectId="",name="alt.txt",mimeType="text/plain",size=3)),b"alt"))',
    'db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES (?,?,?,?)",("agent_input","old-queue","imported",__import__("json").dumps(dict(id="old-queue",agentId="imported",userId="initial-admin",status="queued",mode="queue",text="Wartende alte Eingabe"))))',
    'db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES (?,?,?,?)",("file_change","diff","imported",sys.argv[4]))',
    'db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES (?,?,?,?)",("tool_activity","a","imported",sys.argv[5]))',
    'db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES (?,?,?,?)",("project","shared","",sys.argv[6]))',
    'for key in ["one","two"]:db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES (?,?,?,?)",("agent",key,"shared",sys.argv[7].replace("KEY",key)))',
    'db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES (?,?,?,?)",("message","project-history","two",__import__("json").dumps(dict(id="project-history",agentId="two",role="user",content="Aus dem früheren Projekt"))))',
    'db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES (?,?,?,?)",("inference_trace","trace","imported",sys.argv[8]))',
    'for key, attrs in [("personal",{"ownerId":"initial-admin"}),("shared",{}),("jump",{"jumpHostOnly":True})]:db.execute("INSERT INTO resources(kind,id,parent_id,data) VALUES (?,?,?,?)",("machine",key,"",__import__("json").dumps(dict(attrs,id=key,name=key))))',
    "db.commit()",
  ].join("\n"),
  old,
  JSON.stringify({
    id: "imported",
    chatOwnerId: "initial-admin",
    role: "main",
    name: "Historie",
    requireVpn: true,
    // The historical provider name alone must never enable native writes.
    providerId: "native",
    chatPinned: true,
  }),
  JSON.stringify({
    id: "a",
    agentId: "imported",
    role: "user",
    content: "vor dem Import",
    attachments: [
      { id: "from-legacy", name: "alt.txt", mimeType: "text/plain" },
    ],
    wire: "hidden",
  }),
  JSON.stringify({
    id: "diff",
    agentId: "imported",
    messageId: "a",
    patch: "+some old work",
    path: "draft.txt",
  }),
  JSON.stringify({
    id: "a",
    agentId: "imported",
    activities: [{ name: "exec", content: "test", wire: "hidden" }],
  }),
  JSON.stringify({ id: "shared", ownerId: "initial-admin", name: "Legacy" }),
  JSON.stringify({ id: "KEY", role: "main", projectId: "shared", name: "KEY" }),
  JSON.stringify({
    agentId: "imported",
    outcome: "failed",
    wire: "hidden",
    attempts: [{ number: 1, outcome: "interrupted", wire: "hidden" }],
  }),
]);
const original = readFileSync(old);
execFileSync(binary, ["-migrate-from", old, "-db", file]);
expect(original.equals(readFileSync(old))).toBe(true);
// Browser tests exercise the VM worker protocol without requiring KVM.
const transport = join(work, "vm-worker-fixture");
const workerLog = join(work, "workers");
const uncertainMarker = join(work, "incomplete-tool");
const shellArg = (value) => "'" + value.replaceAll("'", "'\\''") + "'";
writeFileSync(
  transport,
  [
    "#!/bin/sh",
    "for command do :; done",
    'case "$command" in',
    '  *" sh serve "*)',
    `    printf '%s\\n' "$$" >> ${shellArg(workerLog)}`,
    `    cd ${shellArg(work)} || exit 1`,
    "    export ZENTRALE_SANDBOX=microvm",
    `    exec ${shellArg(resolve(binary))} -vm-worker-v2 ;;`,
    `  *" sh clear "*|*" sh usage "*) echo '{"bytes":0,"exists":false}' ;;`,
    "  *) exit 1 ;;",
    "esac",
    "",
  ].join("\n"),
  { mode: 0o700 },
);
const requests = [];
const routes = [];
const longToolPrompt =
  "Dateifreigabe mit mehr als acht Werkzeugaufrufen testen";
const clockPrompt = "Wann läuft die nächste Folge?";
const toolProbeCalls = 12;
let catalogOffline = false;
let holdToolReply = true;
let releaseFirstReply;
const firstReply = new Promise((resolve) => {
  releaseFirstReply = resolve;
});
let releaseFirstAnswer;
const firstAnswer = new Promise((resolve) => {
  releaseFirstAnswer = resolve;
});
let finishFirstAnswer;
const firstAnswerFinished = new Promise((resolve) => {
  finishFirstAnswer = resolve;
});
const provider = createServer(async (req, res) => {
  let data = "";
  for await (const part of req) data += part;
  const secondary = req.url.startsWith("/second/");
  const personalKey =
    !secondary && req.headers.authorization === "Bearer own-fixture-key";
  if (
    !personalKey &&
    req.headers.authorization !==
      (secondary ? "Bearer second-token" : "Bearer fixture-token")
  ) {
    res.writeHead(401).end();
    return;
  }
  if (req.method === "GET" && req.url === "/second/models") {
    if (catalogOffline) return res.writeHead(502).end();
    return res.writeHead(200).end(
      JSON.stringify({
        data: [
          {
            id: "discovered",
            context_length: 64000,
            pricing: { prompt: "0.000002", completion: "0.000004" },
          },
          {
            id: "fixture",
            context_length: 32000,
            supported_reasoning_levels: [{ effort: "low" }, { effort: "high" }],
          },
          { id: "embedding-only" },
        ],
      }),
    );
  }
  const input = JSON.parse(data);
  routes.push(personalKey ? "personal" : secondary ? "second" : "first");
  requests.push(input);
  if (
    requests.length === 1 ||
    input.messages.at(-1).content === "failure passage" ||
    (input.messages.at(-1).content === "Nebenfrage" &&
      requests.filter((r) => r.messages.at(-1).content === "Nebenfrage")
        .length === 1)
  ) {
    res.writeHead(502).end();
    return;
  }
  res.writeHead(200, { "content-type": "text/event-stream" });
  const delta = (content, finish_reason = null) =>
    "data: " +
    JSON.stringify({ choices: [{ delta: { content }, finish_reason }] }) +
    "\n\n";
  const last = input.messages.at(-1);
  const firstContent = input.messages[0]?.content;
  if (
    typeof firstContent === "string" &&
    firstContent.startsWith("Check the user's instruction")
  ) {
    const { instruction } = JSON.parse(last.content);
    res.end(
      delta(instruction.includes("Ablehnung") ? "DENY" : "ALLOW", "stop") +
        "data: [DONE]\n\n",
    );
    return;
  }
  const func = (name, args, id = "call-" + name) => {
    const encoded = JSON.stringify(args);
    const event = (tool, finish_reason) =>
      "data: " +
      JSON.stringify({
        choices: [
          { delta: { tool_calls: [{ index: 0, ...tool }] }, finish_reason },
        ],
      }) +
      "\n\n";
    res.write(
      event(
        {
          type: "function",
          id,
          function: { name, arguments: encoded.slice(0, 8) },
        },
        null,
      ),
    );
    res.end(
      event({ function: { arguments: encoded.slice(8) } }, "tool_calls") +
        "data: [DONE]\n\n",
    );
  };
  if (last.content === "Dateifreigaben im Test auflisten") {
    return func("share_list", {});
  }
  if (
    input.messages.some(
      (message) =>
        message.role === "user" && message.content === longToolPrompt,
    )
  ) {
    const calls = input.messages.filter((message) =>
      message.tool_call_id?.startsWith("share-probe-"),
    );
    if (calls.length === toolProbeCalls) {
      res.end(
        delta("Antwort mit den vorhandenen Ergebnissen", "stop") +
          "data: [DONE]\n\n",
      );
      return;
    }
    const id = `share-probe-${calls.length}`;
    if (calls.length === 1) {
      const { shares } = JSON.parse(calls[0].content);
      return func(
        "share_search",
        {
          shareId: shares[0].id,
          query: "Auftrag Köln",
          cursor: "fixture-pagination-marker",
        },
        id,
      );
    }
    return func("share_list", {}, id);
  }
  if (last.tool_call_id === "call-share_list") {
    const shares = JSON.parse(last.content).shares;
    res.end(
      delta(shares.map((share) => share.name).join(", "), "stop") +
        "data: [DONE]\n\n",
    );
    return;
  }
  if (last.content === "Recover completed tools") {
    return func(
      "run_shell",
      { command: "printf private-tool-output-0" },
      "vm-probe-0",
    );
  }
  if (last.tool_call_id?.startsWith("vm-probe-")) {
    const count = Number(last.tool_call_id.slice("vm-probe-".length)) + 1;
    if (
      count < toolProbeCalls ||
      (count === toolProbeCalls && !holdToolReply)
    ) {
      return func(
        "run_shell",
        { command: `printf private-tool-output-${count}` },
        `vm-probe-${count}`,
      );
    }
    if (holdToolReply) {
      res.write(delta("Restoring tools", null));
    } else {
      res.end(
        delta("Restored private-tool-output", "stop") + "data: [DONE]\n\n",
      );
    }
    return;
  }
  const uncertain = {
    command: `printf 'started\\n' >> ${shellArg(uncertainMarker)} && sleep 45`,
  };
  if (last.content === "Recover interrupted tool") {
    return func("run_shell", uncertain);
  }
  if (last.content === clockPrompt) {
    return func("run_shell", { command: "date -u; date" });
  }
  if (last.tool_call_id === "call-run_shell") {
    const output = JSON.parse(last.content);
    if (output.currentTimeUtc) {
      res.end(
        delta("Uhrzeit für die Websuche vorhanden", "stop") +
          "data: [DONE]\n\n",
      );
      return;
    }
    if (
      output.error?.includes("before the connection closed") ||
      output.error?.includes("before the command result could be confirmed")
    ) {
      return func("run_shell", uncertain, "repeated-uncertain-call");
    }
  }
  if (last.tool_call_id === "repeated-uncertain-call") {
    res.end(
      delta(JSON.parse(last.content).error ?? "repeated", "stop") +
        "data: [DONE]\n\n",
    );
    return;
  }
  if (
    last.content === "Nutze den Humanizer. Gib mir das Ergebnis als Datei." ||
    last.content === "Nutze den Humanizer. Ablehnung testen." ||
    last.content === "Nutze den Humanizer. Verbindungsfehler testen."
  ) {
    return func("humanize_text", {
      texts: [
        last.content.includes("Verbindungsfehler")
          ? "failure passage"
          : "test passage",
      ],
      network: true,
    });
  }
  if (last.role === "tool" && last.tool_call_id === "call-humanize_text") {
    if (JSON.parse(last.content).error) {
      res.end(delta("Andere Teile erledigt.", "stop") + "data: [DONE]\n\n");
      return;
    }
    return func("deliver_file", {
      name: "Brief.txt",
      content: JSON.parse(last.content).texts[0],
    });
  }
  if (last.content === "Bitte als ZIP.") {
    return func("deliver_file", {
      name: "Arbeit.zip",
      files: [
        { name: "paper.tex", content: "Übersicht" },
        { name: "daten/März.csv", content: "x,y\n1,2\n" },
      ],
    });
  }
  if (last.tool_call_id === "call-deliver_file") {
    res.write(delta("Antwort noch nicht fertig"));
    return;
  }
  if (last.content === "test passage") {
    const counts = secondary
      ? 'data: {"choices":[],"usage":{"prompt_tokens":11,"completion_tokens":5,"prompt_tokens_details":{"cached_tokens":3}}}\n\n'
      : "";
    res.end(delta("Überarbeiteter Text", "stop") + counts + "data: [DONE]\n\n");
    return;
  }
  if (
    last.content === "Fehlerhafte Funktion" &&
    requests.filter((r) => r.messages.at(-1).content === last.content)
      .length === 1
  ) {
    return func("humanize_text", {
      texts: ["nicht freigegeben"],
      network: true,
    });
  }
  if (last.content === "meine erste Nachricht") {
    await firstReply;
    res.write(
      'data: {"choices":[{"delta":{"reasoning_content":"Flüchtiger Denktext"}}]}\n\n',
    );
    await firstAnswer;
  }
  res.write(delta("Erster Teil"));
  if (last.content === "meine erste Nachricht") {
    await firstAnswerFinished;
  } else {
    await sleep(last.content === "warten" ? 3000 : 350);
  }
  const counts = {
    prompt_tokens: 11,
    completion_tokens: 5,
    prompt_tokens_details: { cached_tokens: 3 },
    content: "hidden usage field",
  };
  res.end(
    delta(" und zweiter Teil", "stop") +
      "data: " +
      JSON.stringify({ choices: [], usage: counts }) +
      "\n\ndata: [DONE]\n\n",
  );
});
provider.listen(0, "127.0.0.1");
await once(provider, "listening");
const key = join(work, "test.key");
writeFileSync(key, "fixture-token");
const addr = "127.0.0.1:19834";
const baseURL = "http://" + addr;
let server;
const configured = join(work, "configured.sqlite");
const endpoint =
  "http://127.0.0.1:" + provider.address().port + "/v1/chat/completions";
async function start(managed = false, override = !managed) {
  server = spawn(
    binary,
    ["-addr", addr, "-db", managed ? configured : file, "-frontend", assets],
    {
      stdio: ["ignore", "inherit", "inherit"],
      env: {
        PATH: process.env.PATH,
        ZENTRALE_INFERENCE_DIR: work,
        ZENTRALE_NODE: process.execPath,
        ZENTRALE_SSH_KEYGEN: process.env.ZENTRALE_SSH_KEYGEN,
        ZENTRALE_GOOSE_BINARY: process.env.ZENTRALE_GOOSE_BINARY,
        ZENTRALE_SSH: transport,
        ...(override && {
          ZENTRALE_API_KEY_FILE: key,
          ZENTRALE_MODEL: "fixture",
          ZENTRALE_MODELS: "gpt-5.3-fixture,other",
          ZENTRALE_CHAT_URL: endpoint,
        }),
      },
    },
  );
  await expect
    .poll(async () => {
      try {
        return (await fetch(baseURL + "/healthz")).status;
      } catch {
        return 0;
      }
    })
    .toBe(204);
}
async function nativeForm(page) {
  await expect(page.locator("#panel")).toHaveAttribute("data-native-body", "");
  await expect
    .poll(() =>
      page.evaluate(() => {
        const active = document.activeElement;
        return active?.tagName === "TEXTAREA" && active.id === "";
      }),
    )
    .toBe(true);
}

async function searchNativePicker(page, query) {
  await nativeForm(page);
  await page.keyboard.press("Control+a");
  await page.keyboard.insertText(query);
  await expect(page.locator('#panel input[role="combobox"]')).toHaveValue(
    query,
  );
}

async function openHome(page) {
  const ready = page
    .waitForEvent("websocket", (socket) => socket.url().includes("/events?"))
    .then((socket) =>
      socket.waitForEvent(
        "framereceived",
        ({ payload }) => JSON.parse(payload).requestId === "index",
      ),
    );
  await page.goto("/#/chats");
  await ready;
}
const workerPids = () =>
  existsSync(workerLog)
    ? (readFileSync(workerLog, "utf8").match(/^[0-9]+$/gm) ?? [])
    : [];
const profiles = () =>
  readdirSync("/dev/shm").filter((name) =>
    name.startsWith(`zentrale-goose-${server?.pid}-`),
  );
const workerAlive = (pid) => {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    return (
      stat.slice(stat.lastIndexOf(")") + 2, stat.lastIndexOf(")") + 3) !== "Z"
    );
  } catch (error) {
    if (error.code === "ENOENT") return false;
    throw error;
  }
};
async function stop() {
  if (server?.exitCode === null && server.signalCode === null) {
    server.kill();
    const [exit] = await once(server, "exit");
    expect(exit).toBe(0);
  }
  await expect.poll(() => workerPids().filter(workerAlive)).toEqual([]);
  expect(profiles()).toEqual([]);
  rmSync(workerLog, { force: true });
}

let browser;
try {
  await start();
  browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
    args: [
      "--enable-unsafe-swiftshader",
      "--use-angle=swiftshader",
      "--disable-webgpu",
    ],
  });
  const context = await browser.newContext({
    baseURL,
    viewport: { width: 1140, height: 736 },
  });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => {
    console.error(error.message);
    errors.push(error.message);
  });
  const events = [];
  page.on("websocket", (socket) =>
    socket.on("framereceived", ({ payload }) =>
      events.push(JSON.parse(payload)),
    ),
  );
  const call = (query, variables = {}, headers = {}) =>
    context.request.post("/api", {
      data: { query, variables },
      // A restart invalidates pooled sockets even though the next server uses the same port.
      headers: { Origin: baseURL, Connection: "close", ...headers },
    });
  const api = async (...args) => {
    const res = await call(...args);
    const data = await res.json();
    if (!res.ok())
      throw Error(args[0] + " " + res.status() + " " + data.message);
    return data;
  };
  const installWorker = async () => {
    const key = (await api("generateSSHKey", { compatibility: true }))
      .generateSSHKey;
    await api("trustHostKey", {
      trust: "trust",
      publicKey: "127.0.0.1 " + key.publicKey,
    });
    await api("saveMachine", {
      input: {
        id: "vm-fixture",
        name: "VM worker fixture",
        ownerId: "",
        host: "127.0.0.1",
        user: "fixture",
        port: 22,
        keyId: key.id,
        sandbox: "microvm",
      },
    });
  };
  expect(
    (await call("setup", {}, { Origin: "https://another.invalid" })).status(),
  ).toBe(403);
  expect((await api("status")).status.needsSetup).toBe(true);
  const wasm = page.waitForResponse((r) => r.url().endsWith(".wasm"));
  await page.goto("/");
  const headers = (await wasm).headers();
  expect(headers["content-type"]).toBe("application/wasm");
  expect(["br", "gzip"]).toContain(headers["content-encoding"]);
  expect(headers["cache-control"]).toContain("immutable");
  const password = randomUUID();
  await nativeForm(page);
  await page.keyboard.press("Tab");
  await page.keyboard.insertText(password);
  await expect(page.locator('[name="password"]')).toHaveValue(password);
  await page.keyboard.press("Tab");
  await page.keyboard.insertText(password);
  await page.keyboard.press("Enter");
  await expect(page.locator("#controls")).toHaveAttribute(
    "data-step",
    "author",
  );
  const authorName = page.locator('[name="identity.name"]');
  await expect(authorName).toHaveAttribute("data-gpui-focused", "");
  await page.keyboard.insertText("Browser Test");
  await expect(authorName).toHaveValue("Browser Test");
  await page.keyboard.press("Tab");
  await page.keyboard.insertText("browser@example.test");
  await expect(page.locator('[name="identity.email"]')).toHaveValue(
    "browser@example.test",
  );
  await page.keyboard.press("Enter");
  await expect(page.locator("canvas")).toBeVisible({ timeout: 30000 });
  await expect
    .poll(() => events.some((e) => e.requestId === "index"), { timeout: 30000 })
    .toBe(true);
  expect((await api("commitIdentity")).commitIdentity).toEqual({
    name: "Browser Test",
    email: "browser@example.test",
  });
  expect((await api("sidebar")).start).toEqual({
    connected: true,
    providerKind: "openai",
    providerId: "native",
    model: "fixture",
    reasoningLevel: "default",
  });
  // A chat can exist before a compute target or workspace does.
  expect(await api("placement")).toMatchObject({ local: false });
  const unplaced = (
    await api("createConversation", { target: "", network: "direct" })
  ).createConversation.id;
  expect((await api("agentWorkspaces")).agentWorkspaces).toEqual([]);
  expect(requests).toHaveLength(0);
  await api("deleteConversation", { id: unplaced });
  await installWorker();
  expect((await api("modelServer")).modelServer.locked).toBe(true);
  expect((await call("saveModelServer", { disconnect: true })).ok()).toBe(
    false,
  );
  const draft = page.locator("#draft");
  await expect(draft).toBeVisible();
  await draft.fill("Ungesendeter Entwurf");
  await page.keyboard.press("Control+k");
  await expect(draft).toBeHidden();
  await page.keyboard.press("Escape");
  await expect(draft).toBeVisible();
  await page.mouse.click(100, page.viewportSize().height - 64);
  await expect(page).toHaveURL(/#\/settings\/personal$/);
  await expect(draft).toBeHidden();
  // Opening the same group in the other scope must preserve the draft.
  await expect(async () => {
    await page.mouse.click(100, 243);
    await expect(page).toHaveURL(/#\/settings\/personal\/models$/, {
      timeout: 500,
    });
  }).toPass();
  await page.mouse.click(100, 468);
  await expect(page).toHaveURL(/#\/settings\/admin\/models$/);
  await page.mouse.click(100, 516);
  await expect(page).toHaveURL(/#\/settings\/personal\/models$/);
  await page.goto("/#/settings/personal/appearance");
  await expect(async () => {
    await page.mouse.click(1064, 258);
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark", {
      timeout: 500,
    });
  }).toPass();
  await page.mouse.click(33, 29);
  await expect(draft).toBeVisible();
  await expect(draft).toHaveValue("Ungesendeter Entwurf");
  const commandSelection = page.locator("#command-selection");
  await draft.fill("/");
  await expect(commandSelection).toHaveText(/^\/model, /);
  await draft.press("ArrowDown");
  await expect(commandSelection).toHaveText(/^\/vpn, /);
  await draft.press("ArrowDown");
  await expect(commandSelection).toHaveText(/^\/tor, /);
  await draft.press("v");
  await expect(draft).toHaveValue("/v");
  await expect(commandSelection).toHaveText(/^\/vpn, /);
  await draft.press("Backspace");
  await expect(commandSelection).toHaveText(/^\/model, /);
  await draft.press("ArrowDown");
  await expect(commandSelection).toHaveText(/^\/vpn, /);
  await draft.press("Enter");
  await expect(draft).toHaveValue("");
  await expect(commandSelection).toBeEmpty();
  await expect(page.locator("#panel")).toBeHidden();
  await expect(page.locator("html")).not.toHaveAttribute("data-kit-dialog", "");
  await draft.fill("/");
  await draft.press("Escape");
  await expect(draft).toHaveValue("");
  await expect(commandSelection).toBeEmpty();
  const imported = await api("conversation", { id: "imported" });
  expect(imported.conversation.imported).toBe(true);
  expect(
    (await api("usageSummary", { id: "imported" })).inferenceTraces,
  ).toEqual([
    expect.objectContaining({
      outcome: "failed",
      attemptCount: 1,
      attempts: [{ number: 1, outcome: "interrupted" }],
    }),
  ]);
  expect(imported.conversation.messages[0].content).toBe("vor dem Import");
  expect(imported.conversation.messages[0]).not.toHaveProperty("wire");
  expect(imported.conversation.messages[0].attachments).toMatchObject([
    { id: "from-legacy" },
  ]);
  expect(
    (
      await call("submitInput", {
        id: "msg",
        agentId: "imported",
        text: "unzulässig",
        mode: "steer",
      })
    ).status(),
  ).toBe(400);
  expect(imported.conversation.messages[0].activities).toEqual([
    { name: "exec", content: "test" },
  ]);
  expect(imported.conversation.messages[0].changes[0].path).toBe("draft.txt");
  expect(requests).toHaveLength(0);
  const directoryIds = async () =>
    (await api("conversationDirectory")).conversationDirectory
      .map((chat) => chat.id)
      .sort();
  const existingChats = await directoryIds();
  await chooseCommand(page, "Neue Unterhaltung");
  await expect(page).toHaveURL(/#\/chats$/);
  expect(await directoryIds()).toEqual(existingChats);
  const id = (await api("createConversation", { network: "vpn" }))
    .createConversation.id;
  await page.goto("/#/chats/" + id);
  await expect(draft).toHaveAttribute("data-conversation", id);
  await page.mouse.click(100, 33);
  await expect(page).toHaveURL(/#\/chats$/);
  await expect(draft).not.toHaveAttribute("data-conversation", /.+/);
  expect(await directoryIds()).toEqual([...existingChats, id].sort());
  await page.goto("/#/chats/" + id);
  await expect(draft).toHaveAttribute("data-conversation", id);
  const requiresVpn = async () =>
    (await api("conversation", { id })).conversation.agent.requireVpn;
  expect(await requiresVpn()).toBe(true);
  expect(
    (await call("createConversation", { requireVpn: "false" })).status(),
  ).toBe(400);
  const protectedInput = {
    id: "no-bypass",
    agentId: id,
    text: "Nur mit VPN",
    mode: "steer",
  };
  expect((await call("submitInput", protectedInput)).status()).toBe(400);
  expect(requests).toHaveLength(0);
  await expect(draft).toBeVisible();
  await draft.fill("/appearance");
  await expect(commandSelection).toBeEmpty();
  await draft.fill("/status");
  await expect(commandSelection).toBeEmpty();
  await draft.fill("/repositories");
  await expect(commandSelection).toBeEmpty();
  await draft.fill("");
  const network = async () =>
    (await api("conversation", { id })).conversation.agent.network;
  expect(await network()).toBe("vpn");
  const command = async (value) => {
    await draft.fill(value);
    await expect(commandSelection).toHaveText(new RegExp(`^${value}, `));
    await draft.press("Enter");
  };
  const switchNetwork = async (value, mode) => {
    await command(value);
    await expect.poll(network).toBe(mode);
    await expect(page.locator("#panel")).toBeHidden();
    await expect(page.locator("html")).not.toHaveAttribute(
      "data-kit-dialog",
      "",
    );
  };
  await switchNetwork("/tor", "tor");
  expect((await call("submitInput", protectedInput)).status()).toBe(400);
  expect(requests).toHaveLength(0);
  expect(
    (await call("setConversationVPN", { id, network: "other" })).status(),
  ).toBe(400);
  expect(await network()).toBe("tor");
  await switchNetwork("/tor", "direct");
  await api("setConversationTarget", { id, target: "" });
  await switchNetwork("/vpn", "vpn");
  await switchNetwork("/vpn", "direct");
  await api("setConversationTarget", { id, target: "machine:vm-fixture" });
  expect(await requiresVpn()).toBe(false);
  expect(await network()).toBe("direct");
  const draftWidth = async () => (await draft.boundingBox())?.width ?? 0;
  const mainDraftWidth = await draftWidth();
  await page.goto("/#/chats");
  await expect(draft).not.toHaveAttribute("data-conversation", /.+/);
  await command("/side");
  const sidePicker = page.getByRole("region", {
    name: "Nebenfrage zum Verlauf",
  });
  const sideChoice = sidePicker.getByRole("combobox");
  await expect(sideChoice).toBeFocused();
  await expect(sidePicker.getByRole("option")).toHaveCount(1);
  await sideChoice.press("Enter");
  await expect(page).toHaveURL(new RegExp("/" + id + "$"));
  const sideDraft = page.locator("#side-draft");
  await expect(sideDraft).toBeVisible();
  await expect.poll(draftWidth).toBeLessThan(mainDraftWidth);
  await sideDraft.press("Escape");
  await expect(sideDraft).toBeHidden();
  await expect.poll(draftWidth).toBe(mainDraftWidth);

  const effort = page.locator(
    '#panel input[role="combobox"][aria-label="Stufe"]',
  );
  await command("/thinking");
  await nativeForm(page);
  await expect(effort).toHaveAttribute("placeholder", "Denkstufe suchen");
  await expect(page.locator("#apply")).toBeHidden();
  await expect(page.locator("html")).not.toHaveAttribute("data-kit-dialog", "");
  const activeOption = page.locator(
    '#panel [role="option"][aria-selected="true"]',
  );
  await expect(activeOption).toHaveText("Provider-Standard");
  await expect(activeOption).toHaveAttribute("aria-current", "true");
  await searchNativePicker(page, "high");
  await expect(activeOption).toHaveText("high");
  await page.keyboard.press("ArrowDown");
  await expect(activeOption).toHaveText("xhigh");
  await expect(activeOption).not.toHaveAttribute("aria-current", "true");
  await page.keyboard.press("ArrowUp");
  await expect(activeOption).toHaveText("high");
  await page.keyboard.press("Enter");
  await expect(draft).toBeFocused();
  const modelSettings = async () =>
    (await api("conversationModels", { id })).conversationModels.main;
  await expect.poll(modelSettings).toMatchObject({
    modelId: "fixture",
    providerId: "native",
    reasoningLevel: "high",
  });
  expect(
    (
      await call("setConversationThinking", {
        id,
        choice: {
          modelId: "stale",
          providerId: "native",
          reasoningLevel: "low",
        },
      })
    ).status(),
  ).toBe(400);
  await command("/model");
  await expect(
    page.getByRole("region", { name: "Modelle der Unterhaltung" }),
  ).toBeVisible();
  await expect(effort).toHaveCount(0);
  await expect(
    page.locator('#panel input[role="combobox"][aria-label="Modell"]'),
  ).toHaveAttribute("placeholder", "Modelle suchen");
  await expect(page.locator("#apply")).toBeHidden();
  await nativeForm(page);
  await page.keyboard.press("Enter");
  await expect(page.locator("#panel")).toBeHidden();
  await expect(effort).toHaveCount(0);
  await expect
    .poll(modelSettings)
    .toMatchObject({ modelId: "fixture", reasoningLevel: "high" });
  await command("/thinking");
  await searchNativePicker(page, "kein passender Eintrag");
  await expect(page.locator('#panel [role="listbox"]')).toContainText(
    "Keine Treffer",
  );
  await page.keyboard.press("Enter");
  await expect(effort).toHaveCount(1);
  await page.keyboard.press("Escape");
  await expect(draft).toBeFocused();
  expect((await modelSettings()).reasoningLevel).toBe("high");
  await command("/thinking");
  await searchNativePicker(page, "Provider-Standard");
  await page.keyboard.press("Enter");
  await expect.poll(modelSettings).toMatchObject({ reasoningLevel: "default" });
  const keys = async (id, compatible = false) =>
    (await api("conversationKeys", { id, compatible })).conversationKeys;
  const placement = async (id) =>
    (await api("placement", { id })).targets.map((t) => t.id);
  expect(await placement(id)).toEqual(["vm-fixture"]);
  expect(
    (
      await call("setConversationTarget", { id, target: "machine:personal" })
    ).ok(),
  ).toBe(false); // The imported placeholder has neither SSH access nor a VM worker.
  expect(
    (await call("setConversationTarget", { id, target: "machine:jump" })).ok(),
  ).toBe(false);
  const ssh = "git@example.org:group/code.git",
    https = "https://example.org/other.git";
  const repo = (url, options = {}) =>
    api("setConversationRepository", { id, url, ...options });
  const sources = async () =>
    (await api("repositories", { id })).agent.repositories;
  await repo(ssh, { writable: true });
  await repo(https);
  expect(await sources()).toEqual([
    { url: ssh, readOnly: false },
    { url: https, readOnly: true },
  ]);
  await draft.fill("/rep");
  await expect(commandSelection).toHaveText(/^\/repos, /);
  await draft.press("ArrowDown");
  await expect(commandSelection).toHaveText(/^\/attach-repo, /);
  await draft.press("ArrowDown");
  await expect(commandSelection).toHaveText(/^\/detach-repo, /);
  await draft.press("ArrowDown");
  await expect(commandSelection).toHaveText(/^\/repos, /);
  await draft.press("Enter");
  const connectedRepos = page.getByRole("region", { name: "Git-Quellen" });
  await expect(connectedRepos.getByText(ssh, { exact: true })).toBeVisible();
  await expect(connectedRepos.getByText(https, { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(connectedRepos).toBeHidden();
  expect(
    (
      await call("setConversationRepository", {
        id,
        url: https,
        writable: true,
      })
    ).ok(),
  ).toBe(false);
  const detachPicker = page.getByRole("region", { name: "Git-Quelle trennen" });
  const detachSearch = detachPicker.locator('input[role="combobox"]');
  await command("/detach-repo");
  await nativeForm(page);
  await expect(detachSearch).toHaveAttribute(
    "placeholder",
    "Repositories suchen",
  );
  await expect(page.locator("#apply")).toBeHidden();
  await expect(detachPicker.locator('[role="option"]')).toHaveText([
    ssh,
    https,
  ]);
  await expect(activeOption).toHaveText(ssh);
  await page.keyboard.press("ArrowDown");
  await expect(activeOption).toHaveText(https);
  await page.keyboard.press("Enter");
  await expect(detachPicker.getByText(https, { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(detachPicker).toBeHidden();
  expect(await sources()).toHaveLength(2);
  await command("/detach-repo");
  await searchNativePicker(page, "other");
  await expect(detachPicker.locator('[role="option"]')).toHaveText([https]);
  await page.keyboard.press("Enter");
  const detachConfirm = detachPicker.getByRole("button", {
    name: "Trennen",
    exact: true,
  });
  await detachConfirm.click();
  await expect.poll(sources).toEqual([{ url: ssh, readOnly: false }]);
  await expect(detachPicker).toBeHidden();
  await command("/detach-repo");
  await nativeForm(page);
  await expect(activeOption).toHaveText(ssh);
  await page.keyboard.press("Enter");
  await expect(detachPicker.locator('[role="option"]')).toHaveCount(0);
  await expect(detachPicker.getByText(ssh, { exact: true })).toBeVisible();
  await detachConfirm.click();
  await expect.poll(sources).toEqual([]);
  await expect(detachPicker).toBeHidden();
  await command("/detach-repo");
  await expect(detachPicker).toContainText(
    "Diese Unterhaltung hat keine Git-Quellen.",
  );
  await page.keyboard.press("Escape");
  await expect(detachPicker).toBeHidden();
  await command("/repos");
  await expect(connectedRepos).toContainText(
    "Diese Unterhaltung hat keine Git-Quellen.",
  );
  await page.keyboard.press("Escape");
  await expect(connectedRepos).toBeHidden();
  const githubRepo = {
    id: "example/keyboard",
    fullName: "example/keyboard",
    sshUrl: "git@github.com:example/keyboard.git",
    provider: "github-fixture",
    providerName: "GitHub",
    private: true,
  };
  const gitlabRepo = {
    id: "42",
    fullName: "people/keyboard",
    sshUrl: "git@gitlab.com:people/keyboard.git",
    provider: "gitlab-fixture",
    providerName: "GitLab",
  };
  const forgejoRepo = {
    id: "docs/handbook",
    fullName: "docs/handbook",
    sshUrl: "git@forgejo.example.test:docs/handbook.git",
    provider: "forgejo-fixture",
    providerName: "Forgejo",
  };
  const firstRepositoryPage = [
    githubRepo,
    gitlabRepo,
    ...Array.from({ length: 8 }, (_, index) => {
      const name = `example/source-${index}`;
      return {
        ...githubRepo,
        id: name,
        fullName: name,
        sshUrl: `git@github.com:${name}.git`,
      };
    }),
  ];
  const catalogQueries = [];
  const attachments = [];
  const gitCatalog = async (route) => {
    const { query, variables } = route.request().postDataJSON() ?? {};
    if (query === "gitRepositories") {
      catalogQueries.push(variables);
      const later = variables.offset > 0;
      const more = !later;
      await route.fulfill({
        json: {
          gitRepositories: {
            items: (later ? [forgejoRepo] : firstRepositoryPage).filter(
              (repo) => repo.fullName.includes(variables.search),
            ),
            pages: more ? { "forgejo-fixture": 0 } : {},
            nextOffset: variables.offset + 1,
            connected: true,
            incomplete: more,
            hasMore: more,
          },
        },
      });
    } else if (query === "attachGitRepository") {
      attachments.push(variables);
      await route.fulfill({
        json: { attachGitRepository: { url: gitlabRepo.sshUrl } },
      });
    } else {
      await route.continue();
    }
  };
  await page.route("**/api", gitCatalog);
  await command("/attach-repo");
  const repoPicker = page.getByRole("region", {
    name: "Git-Quelle verbinden",
  });
  const repositorySearch = repoPicker.locator('input[role="combobox"]');
  await nativeForm(page);
  await expect(repositorySearch).toHaveAttribute(
    "placeholder",
    "Repositories suchen",
  );
  await expect(page.locator("#apply")).toBeHidden();
  await expect(page.locator("html")).not.toHaveAttribute("data-kit-dialog", "");
  await expect(repoPicker.locator("#catalog-more")).toHaveCount(0);
  await expect(
    repoPicker.getByText("Repositories", { exact: true }),
  ).toHaveCount(0);
  const repositoryOptions = repoPicker.locator('[role="option"]');
  await expect(repositoryOptions).toHaveCount(firstRepositoryPage.length);
  for (let index = 1; index < firstRepositoryPage.length; index++) {
    await page.keyboard.press("ArrowDown");
  }
  await expect(repositoryOptions.last()).toHaveText(
    "docs/handbook, Forgejo, öffentlich",
  );
  expect(catalogQueries[0]).toMatchObject({ chat: id, offset: 0, search: "" });
  expect(catalogQueries[0]).not.toHaveProperty("id");
  expect(catalogQueries[1]).toMatchObject({
    offset: 1,
    pages: { "forgejo-fixture": 0 },
  });
  await searchNativePicker(page, "handbook");
  await expect(activeOption).toContainText("docs/handbook");
  await searchNativePicker(page, "keyboard");
  await expect(repoPicker.locator('[role="option"]')).toHaveCount(2);
  await expect(activeOption).toContainText("example/keyboard");
  await page.keyboard.press("ArrowDown");
  await expect(activeOption).toContainText("people/keyboard");
  await page.keyboard.press("Enter");
  await expect(repoPicker).toContainText(gitlabRepo.sshUrl);
  await repoPicker.getByRole("button", { name: "Verbinden" }).click();
  await expect
    .poll(() => attachments)
    .toEqual([
      expect.objectContaining({
        id,
        provider: gitlabRepo.provider,
        repo: "42",
      }),
    ]);
  await expect(repoPicker).toBeHidden();
  for (const url of [ssh, "ssh://git@example.org:2222/org/code.git", https]) {
    await command("/attach-repo");
    await expect(repoPicker.getByText("Adresse manuell eingeben")).toHaveCount(
      0,
    );
    await searchNativePicker(page, url);
    await expect(activeOption).toHaveText(url);
    await page.keyboard.press("Enter");
    await expect(repoPicker.getByText(url, { exact: true })).toBeVisible();
    await repoPicker.getByRole("button", { name: "Verbinden" }).click();
    await expect.poll(sources).toEqual([{ url, readOnly: true }]);
    await expect(repoPicker).toBeHidden();
    await repo(url, { remove: true });
  }
  await page.unroute("**/api", gitCatalog);
  expect(await sources()).toEqual([]);
  const primary = await keys(id);
  expect(primary.publicKey).toMatch(/^ssh-mldsa44-ed25519 [A-Za-z0-9+/=]+$/);
  expect(primary.compatiblePublicKey).toBe("");
  const both = await keys(id, true);
  expect(both.compatiblePublicKey).toMatch(
    /^ecdsa-sha2-nistp521 [A-Za-z0-9+/=]+$/,
  );
  expect(both.publicKey).toBe(primary.publicKey);
  expect(JSON.stringify(both)).not.toContain("PRIVATE KEY");
  const chat = async () => (await api("conversation", { id })).conversation;
  const model = {
    providerId: "native",
    modelId: "fixture",
    reasoningLevel: "default",
  };
  const secondModel = {
    ...model,
    modelId: "gpt-5.3-fixture",
    reasoningLevel: "medium",
  };
  const presets = async () =>
    (await api("modelPresetPolicy")).modelPresetPolicy;
  const choose = (choice, role = "main") => ({ agentId: id, choice, role });
  expect((await presets()).defaults.main).toMatchObject(model);
  const accountPolicy = await api("modelPresetPolicy", { personal: true });
  expect(accountPolicy.modelPresetPolicy.defaults.main).toEqual({
    providerId: model.providerId,
    modelId: model.modelId,
  });
  expect(accountPolicy.personalModelDefaults.main).toEqual({});
  expect((await chat()).conversationModels.main).toMatchObject(model);
  expect((await chat()).conversationModels.approver.reasoningLevel).toBe("low");
  expect((await call("setConversationModel", choose(secondModel))).ok()).toBe(
    false,
  );
  expect(
    (await api("models", { providerId: "native", search: "5.3" })).models.map(
      (m) => m.id,
    ),
  ).toEqual([secondModel.modelId]);
  const policy = {
    revision: 0,
    defaults: { main: model },
    presets: [model, secondModel],
  };
  expect(
    (await api("setModelPresetPolicy", policy)).setModelPresetPolicy.revision,
  ).toBe(1);
  expect((await call("setModelPresetPolicy", policy)).ok()).toBe(false);
  expect(
    (
      await call("setModelPresetPolicy", {
        ...policy,
        revision: 1,
        presets: [{ ...model, modelId: "unknown" }],
      })
    ).ok(),
  ).toBe(false);
  await api(
    "setConversationModel",
    choose({ ...secondModel, reasoningLevel: "high" }),
  );
  expect((await chat()).conversationModels.approver).toMatchObject({
    ...secondModel,
    reasoningLevel: "low",
  });
  await api(
    "setConversationModel",
    choose({ ...model, reasoningLevel: "medium" }, "approver"),
  );
  expect((await chat()).conversationModels.approver.modelId).toBe(
    model.modelId,
  );
  await api(
    "setConversationModel",
    choose({ providerId: "", modelId: "", reasoningLevel: "" }, "approver"),
  );
  expect((await chat()).conversationModels.approver.modelId).toBe(
    secondModel.modelId,
  );
  const submissions = [];
  const interruptSubmission = async (route) => {
    const body = route.request().postDataJSON();
    if (body?.query !== "submitInput") return route.continue();
    submissions.push(body.variables.id);
    if (submissions.length === 1)
      return route.fulfill({ status: 500, json: { message: "Restart" } });
    if (submissions.length === 2) return route.fulfill({ json: {} });
    return route.continue();
  };
  await page.route("**/api", interruptSubmission);
  await expect(draft).toBeVisible();
  await draft.fill("meine erste Nachricht");
  await draft.press("Enter");
  const responseStatus = page.locator("#response-status");
  await expect(responseStatus).toHaveText("Arbeitet …", { timeout: 25000 });
  releaseFirstReply();
  await expect(responseStatus).toHaveText("Denkt nach …");
  expect(
    events.some(
      (e) =>
        e.type === "response" &&
        JSON.parse(e.data).thinking === "Flüchtiger Denktext",
    ),
  ).toBe(true);
  releaseFirstAnswer();
  await expect
    .poll(
      () =>
        events.some((e) => {
          if (e.type !== "response") return false;
          const frame = JSON.parse(e.data);
          return (
            frame.text === "Erster Teil" &&
            frame.modelName === secondModel.modelId
          );
        }),
      { timeout: 25000 },
    )
    .toBe(true);
  await expect(responseStatus).toHaveText("Arbeitet …");
  finishFirstAnswer();
  await expect(responseStatus).toBeEmpty();
  await expect
    .poll(async () => (await chat()).messages[0]?.content)
    .toBe("Erster Teil und zweiter Teil");
  await page.unroute("**/api", interruptSubmission);
  expect(submissions).toHaveLength(3);
  expect(new Set(submissions).size).toBe(1);
  expect(requests).toHaveLength(2);
  expect(requests[1]).toEqual(requests[0]);
  expect(requests[1]).toMatchObject({
    model: secondModel.modelId,
    reasoning_effort: "high",
  });
  expect(requests[1].stream_options.include_usage).toBe(true);
  await context.grantPermissions(["clipboard-read", "clipboard-write"], {
    origin: baseURL,
  });
  await expect(page.locator("#accessible-transcript")).toContainText(
    `${secondModel.modelId}. Erster Teil und zweiter Teil`,
  );
  await expect(page.locator("#accessible-transcript")).not.toContainText(
    "Flüchtiger Denktext",
  );
  // Select across the canvas from the answer back into the prompt.
  await page.mouse.move(420, 207);
  await page.mouse.down();
  await page.mouse.move(730, 103, { steps: 20 });
  await page.mouse.up();
  await page.keyboard.press("Control+C");
  await expect
    .poll(() => page.evaluate(() => navigator.clipboard.readText()))
    .toMatch(/^meine erste Nachricht\nErster Teil\b/);
  await page.mouse.click(1010, 140);
  await expect
    .poll(() => page.evaluate(() => navigator.clipboard.readText()))
    .toBe("meine erste Nachricht");
  await page.mouse.click(330, 235);
  await expect
    .poll(() => page.evaluate(() => navigator.clipboard.readText()))
    .toBe("Erster Teil und zweiter Teil");
  await expect(page.locator("#panel")).toBeHidden();
  await api("setConversationModel", choose(model));
  const updatedChat = await chat();
  expect(updatedChat.conversationModels.main.modelId).toBe(model.modelId);
  expect(updatedChat.messages[0]).toMatchObject({
    content: "Erster Teil und zweiter Teil",
    modelName: secondModel.modelId,
    durationMillis: expect.any(Number),
  });
  await api(
    "setConversationModel",
    choose({ ...secondModel, reasoningLevel: "high" }),
  );
  const usage = async (id) => (await api("usageSummary", { id })).usageSummary;
  const day = (offset) =>
    new Date(Date.now() + offset * 86400000).toISOString().slice(0, 10);
  const range = { from: day(-1), to: day(1) };
  const report = async (filter = {}) =>
    (await api("usageReport", { ...range, ...filter })).usageReport;
  expect(await usage(id)).toMatchObject({
    requestCount: 1,
    inputTokens: 11,
    outputTokens: 5,
    cacheReadTokens: 3,
    unknownPrices: 1,
    unknownTokenCounts: 0,
  });
  // Check the actual examples sent to the model against the shipped renderer.
  expect(
    await page.evaluate(() =>
      performance
        .getEntriesByType("resource")
        .some((r) => r.name.endsWith("zentrale_tikz.wasm")),
    ),
  ).toBe(false);
  const prompt = requests[0].messages
    .filter((m) => m.role === "system")
    .map((m) => m.content)
    .join("\n");
  const example = prompt.match(
    /\\begin\{tikzpicture\}[\s\S]*?\\end\{tikzpicture\}/,
  )?.[0];
  expect(example).toBeTruthy();
  const tikz = await WebAssembly.compile(
    gunzipSync(readFileSync(join(assets, "app", "zentrale_tikz.wasm.gz"))),
  );
  expect(WebAssembly.Module.imports(tikz)).toEqual([]);
  const inline = prompt.match(/\$([^$\n]+)\$ inline/)?.[1];
  const display = prompt.match(/\\\[(.+?)\\\] for a centered/)?.[1];
  for (const [mode, source] of [example, inline, display].entries()) {
    expect(source).toBeTruthy();
    const renderer = new WebAssembly.Instance(tikz).exports;
    const sourceBytes = Buffer.from(source);
    expect(renderer.input(32769)).toBe(0);
    const offset = renderer.input(sourceBytes.length);
    new Uint8Array(renderer.memory.buffer, offset, sourceBytes.length).set(
      sourceBytes,
    );
    const pixels = renderer.render(mode);
    expect(pixels).toBeGreaterThan(0);
    const rgba = new Uint8Array(
      renderer.memory.buffer,
      pixels,
      renderer.width() * renderer.height() * 4,
    );
    if (mode === 0) {
      expect(rgba.some((v) => v < 128)).toBe(true);
    } else {
      expect(renderer.baseline()).toBeGreaterThan(0);
      expect(renderer.baseline()).toBeLessThanOrEqual(1);
      const alpha = rgba.filter((_, i) => i % 4 === 3);
      expect(alpha.some((v) => v > 128)).toBe(true);
      expect(alpha.some((v) => v === 0)).toBe(true);
    }
  }
  const { inferenceTraces } = await api("usageSummary", { id });
  expect(inferenceTraces).toEqual([
    expect.objectContaining({
      attemptCount: 2,
      reasoningLevel: "high",
      tokensKnown: true,
      outputTokens: 5,
    }),
  ]);
  expect(inferenceTraces[0].durationMillis).toBeGreaterThanOrEqual(1000);
  expect(inferenceTraces[0].firstAnswerMillis).toBeLessThanOrEqual(
    inferenceTraces[0].durationMillis,
  );
  expect(JSON.stringify(inferenceTraces)).not.toContain("hidden usage field");
  expect(await report()).toEqual([
    expect.objectContaining({
      requestCount: 1,
      uncachedTokens: 8,
      modelId: secondModel.modelId,
      userId: "initial-admin",
      purpose: "chat",
    }),
  ]);
  expect(await report({ userId: "missing" })).toEqual([]);
  expect(
    (await call("usageReport", { from: day(-400), to: day(1) })).ok(),
  ).toBe(false);
  await chooseCommand(page, "/usage");
  const metrics = page.locator("#panel dl");
  await expect(metrics).toContainText("11 Tokens");
  await expect(metrics.locator("dd")).toHaveText([
    "1",
    "11 Tokens",
    "5 Tokens",
    "Nicht gemeldet",
    "Nicht gemeldet",
    "27 %",
    "Nicht gemeldet",
  ]);
  await page.keyboard.press("Escape");
  await expect(metrics).toBeHidden();
  const receipt = (await chat()).messages[1].id;
  const input = {
    agentId: id,
    id: receipt,
    text: "meine erste Nachricht",
    mode: "steer",
  };
  expect((await api("submitInput", input)).submitInput.id).toBe(receipt);
  expect(
    (
      await call("submitInput", input, { "X-Zentrale-Account": "elsewhere" })
    ).status(),
  ).toBe(401);
  expect(
    (await call("submitInput", { ...input, text: "collision" })).status(),
  ).toBe(400);
  await command("/pin");
  await expect.poll(async () => (await chat()).agent.chatPinned).toBe(true);
  await command("/rename");
  const rename = page.getByRole("region", { name: "Unterhaltung umbenennen" });
  await rename.getByRole("textbox", { name: "Name" }).fill("Testlauf");
  await rename.getByRole("button", { name: "Speichern" }).click();
  await expect.poll(async () => (await chat()).agent.name).toBe("Testlauf");
  await expect(rename).toBeHidden();
  expect(
    (await call("setConversationVPN", { id, required: true })).status(),
  ).toBe(400);
  expect(await requiresVpn()).toBe(false);
  expect(requests).toHaveLength(2);
  await api("submitInput", { ...input, id: "long", text: "warten" });
  await expect.poll(() => requests.length).toBe(3);
  const blockedRepository = await call("attachGitRepository", {
    id,
    provider: githubRepo.provider,
    repo: githubRepo.id,
  });
  expect(blockedRepository.status()).toBe(400);
  expect(await blockedRepository.json()).toMatchObject({
    message: "Halte den Chat an, bevor du eine Git-Quelle verbindest.",
  });
  await api("submitInput", {
    ...input,
    id: "queue",
    mode: "queue",
    text: "danach",
  });
  await api("submitInput", { ...input, id: "steer", text: "Korrektur" });
  await expect
    .poll(async () => (await chat()).messages.length, { timeout: 15000 })
    .toBe(7);
  expect(requests.slice(2).map((r) => r.messages.at(-1).content)).toEqual([
    "warten",
    "Korrektur",
    "danach",
  ]);
  await stop();
  await start();
  expect(await keys(id)).toEqual(both);
  expect((await chat()).agent).toMatchObject({
    name: "Testlauf",
    chatPinned: true,
  });
  expect((await chat()).messages).toHaveLength(7);
  const url = "/attachments/" + id + "/example";
  const download = url + "?download=1";
  const payload = "Hello, résumé <script>alert(1)</script>";
  const upload = (data, account = "initial-admin") =>
    context.request.post(url + "?name=r%C3%A9sum%C3%A9.txt", {
      data: Buffer.from(data),
      headers: { Origin: baseURL, "X-Zentrale-Account": account },
    });
  expect((await upload(payload, "wrong")).status()).toBe(401);
  expect((await call("conversationKeys", { id: "imported" })).ok()).toBe(false);
  expect(
    (
      await context.request.post(
        "/attachments/imported/example?name=example.txt",
        {
          data: Buffer.from(payload),
          headers: { Origin: baseURL, "X-Zentrale-Account": "initial-admin" },
        },
      )
    ).ok(),
  ).toBe(true);
  expect(
    (await api("conversation", { id: "imported" })).conversation.imported,
  ).toBe(true);
  expect((await upload(payload)).ok()).toBe(true);
  expect((await upload(payload)).ok()).toBe(true);
  expect((await upload("changed")).ok()).toBe(false);
  expect((await context.request.get(url)).status()).toBe(404);
  const bytes = await context.request.get(download);
  expect(bytes.headers()["content-security-policy"]).toContain("sandbox");
  expect(await bytes.text()).toBe(payload);
  await api("submitInput", {
    ...input,
    text: "lesen",
    id: "attachment",
    attachmentIds: ["example"],
  });
  await expect.poll(async () => (await chat()).messages.length).toBe(9);
  expect(
    JSON.parse(requests.at(-1).messages.at(-1).content.at(-1).text),
  ).toEqual({
    filename: "résumé.txt",
    size: Buffer.byteLength(payload),
    mime_type: "text/plain",
    vm_path: "$ZENTRALE_INPUTS/1/r_sum_.txt",
  });
  const archive = "/transcript-export/" + id;
  const snapshot = await (await context.request.get(archive)).json();
  expect(snapshot.threads[0].messages).toHaveLength(9);
  expect(
    Buffer.from(snapshot.attachments[id].example, "base64").toString(),
  ).toBe(payload);
  await page.goto("/#/chats/" + id);
  await expect(page.locator("#accessible-transcript")).toContainText("lesen");
  const exported = page.waitForEvent("download");
  await chooseCommand(page, "/export");
  const exportedPath = join(work, "Testlauf.html");
  await (await exported).saveAs(exportedPath);
  const offlineContext = await browser.newContext({ offline: true });
  try {
    const viewer = await offlineContext.newPage();
    const connections = [];
    viewer.on("request", (request) => connections.push(request.url()));
    const local = pathToFileURL(exportedPath).href;
    await viewer.goto(local);
    await expect(viewer.locator("#accessible-transcript")).toContainText(
      "lesen",
    );
    await expect(viewer.locator("canvas").first()).toBeVisible();
    expect(connections).toEqual([local]);
  } finally {
    await offlineContext.close();
  }

  const beforeSide = await usage(id);
  const side = await page.evaluate(async (id) => {
    const endpoint = (path) => location.origin.replace(/^http/, "ws") + path;
    const closed = await new Promise((resolve, reject) => {
      const socket = new WebSocket(endpoint("/private-chat"));
      socket.onmessage = () => reject(Error("unexpected private model"));
      socket.onclose = (e) => resolve(e.reason);
    });
    const data = await new Promise((resolve, reject) => {
      const events = [];
      const socket = new WebSocket(endpoint("/side/" + id));
      const timeout = setTimeout(
        () => reject(Error("side question timed out")),
        12000,
      );
      socket.onmessage = ({ data }) => {
        const msg = JSON.parse(data);
        events.push(msg);
        if (msg.type === "ready" && msg.readOnly === true) {
          socket.send(
            JSON.stringify({ type: "question", text: "Nebenfrage", id: "q1" }),
          );
        } else if (msg.type === "done") {
          clearTimeout(timeout);
          socket.close();
          resolve(events);
        } else if (msg.type === "error") {
          reject(Error(msg.error));
        }
      };
    });
    return { data, closed };
  }, id);
  expect(side.closed).toBe("unconfigured");
  expect(side.data.map((e) => e.type)).toEqual([
    "ready",
    "reset",
    "delta",
    "delta",
    "done",
  ]);
  expect(side.data[0].modelName).toBe(secondModel.modelId);
  expect(side.data[2]).toMatchObject({ text: "Erster Teil", id: "q1" });
  expect(side.data[3]).toMatchObject({ text: " und zweiter Teil", id: "q1" });
  expect(side.data[4]).toMatchObject({
    text: "Erster Teil und zweiter Teil",
    id: "q1",
    durationMillis: expect.any(Number),
  });
  expect(requests.at(-1).messages).toContainEqual({
    role: "user",
    content: "Korrektur",
  });
  expect(JSON.stringify(requests.at(-1))).not.toContain("Hello, résumé");
  expect((await chat()).messages).toHaveLength(9);
  expect((await call("graphql")).ok()).toBe(false);
  expect(await usage(id)).toEqual(beforeSide);
  expect((await context.request.get("/graphql")).status()).toBe(404);

  // Exercise private steering in the same GPUI workspace. The real server
  // rejection without private configuration is covered separately above.
  const frames = [];
  let ended = false;
  let chosen;
  let releasePrivateReply;
  let sendPrivateAnswer;
  let privateTargetAvailable = false;
  const terminalFrames = [];
  await page.route("**/api", (route) => {
    if (route.request().postDataJSON()?.query === "privateTargets")
      return route.fulfill({
        json: {
          local: false,
          targets: privateTargetAvailable
            ? [{ kind: "machine", id: "fixture", name: "Testmaschine" }]
            : [],
          choice: { providerId: "native", modelId: "fixture" },
          choices: [
            {
              providerId: "native",
              providerKind: "openai",
              modelId: "fixture",
            },
            {
              providerId: "tinfoil",
              providerKind: "tinfoil",
              modelId: "private-fixture",
            },
          ],
        },
      });
    return route.continue();
  });
  await page.routeWebSocket(/\/private-chat\?network=tor&choice=1$/, (ws) => {
    const send = (frame) => ws.send(JSON.stringify(frame));
    ws.onClose(() => {
      ended = true;
    });
    ws.onMessage((data) => {
      const frame = JSON.parse(data);
      if (frame.type === "activity") return;
      if (frame.type === "model") {
        chosen = frame.choice;
        send({
          type: "ready",
          model: frame.choice.modelId,
          modelName: "Mistral: Privates Testmodell",
          providerKind: frame.choice.providerId,
          search: "off",
          vm: true,
          uploads: true,
        });
        return;
      }
      if (frame.type === "terminal") {
        terminalFrames.push(frame);
        const reply = (type, payload) =>
          send({
            type: "terminal",
            id: frame.id,
            frame: { type, ...payload },
          });
        switch (frame.frame.type) {
          case "open":
            reply("status", { status: "ready" });
            reply("output", {
              data: Buffer.from("Only in this shell\r\n").toString("base64"),
            });
            break;
          case "ping":
            reply("pong", {});
            break;
          case "resize":
          case "input":
            reply("ack", { sequence: frame.frame.sequence });
        }
        return;
      }
      frames.push(frame);
      if (frame.type === "search") {
        send({ type: "search", enabled: frame.enabled });
        return;
      }
      if (frame.type === "placement") {
        send({ type: "placement", error: null });
        return;
      }
      if (frame.type === "ssh") {
        send({
          type: "ssh",
          accepted: !frame.compatible,
          key: frame.compatible ? "" : "ssh-ed25519 fixture-public-key",
        });
        return;
      }
      send({ type: "accepted", id: frame.id });
      if (frame.file) {
        send({ type: "done", text: "Anhang empfangen." });
      } else if (frame.type === "question") {
        send({
          type: "tool",
          id: "t1",
          activity: {
            name: "humanize_text",
            status: "completed",
            arguments: { text: "Ein Beispiel." },
          },
        });
        releasePrivateReply = () => {
          send({ type: "reasoning_preview", id: "r1", text: "Flüchtig" });
        };
        sendPrivateAnswer = () =>
          send({ type: "delta", id: "r1", text: "Ich überarbeite den Text." });
      } else {
        send({ type: "done", text: "Wir treffen uns morgen." });
      }
    });
  });
  const desktop = page.viewportSize();
  await page.setViewportSize({ width: 360, height: 640 });
  const regular = "Entwurf im regulären Chat";
  await draft.fill(regular);
  await chooseCommand(page, "Privater Chat");
  await expect(page.locator("#panel")).toBeHidden();
  await expect(draft).toHaveAttribute("autocomplete", "off");
  await expect(draft).toHaveValue("");
  expect(chosen).toBeUndefined();
  await draft.fill("/tor");
  await draft.press("Enter");
  await draft.fill("/model");
  await draft.press("Enter");
  await searchNativePicker(page, "private-fixture");
  const privateOption = page.locator('#panel [role="option"]');
  await expect(privateOption.locator(".picker-title")).toContainText(
    "private-fixture",
  );
  await expect(privateOption.locator(".picker-trailing")).toHaveAttribute(
    "data-picker-trailing",
    /TEE.*Prüfung erforderlich/,
  );
  await page.keyboard.press("Enter");
  await expect(draft).toBeVisible();
  expect(chosen).toBeUndefined();
  await draft.fill("Formuliere den Satz um.");
  await draft.press("Enter");
  await expect
    .poll(() => chosen)
    .toEqual({ providerId: "tinfoil", modelId: "private-fixture" });
  await expect.poll(() => frames[0]?.type).toBe("question");
  await chooseCommand(page, "Datenschutz dieses Chats");
  await expect(page.locator("#dialog-announcement")).toContainText(
    "30 Minuten",
  );
  await expect(draft).toBeHidden();
  await page.keyboard.press("Escape");
  await expect(draft).toBeVisible();
  await expect(page.locator("#dialog-announcement")).toBeEmpty();
  await expect(draft).toHaveAttribute("placeholder", "Anweisung schreiben …");
  await expect(responseStatus).toHaveText("Arbeitet …");
  releasePrivateReply();
  await expect(responseStatus).toHaveText("Denkt nach …");
  sendPrivateAnswer();
  await expect(responseStatus).toHaveText("Arbeitet …");
  await expect(draft).toHaveAttribute("placeholder", "Anweisung schreiben …");
  await draft.fill("Bitte kürzer.");
  await draft.press("Enter");
  await expect.poll(() => frames[1]?.type).toBe("steer");
  const transcript = page.getByRole("list", { name: "Unterhaltungsverlauf" });
  await expect(transcript.getByRole("listitem").first()).toHaveText(
    "Du. Formuliere den Satz um.",
  );
  await expect(transcript).toContainText(
    "Privates Testmodell. Wir treffen uns morgen.",
  );
  await expect(responseStatus).toBeEmpty();
  await expect(transcript).not.toContainText("Mistral: Privates Testmodell");
  await expect(transcript).not.toContainText("Ich überarbeite den Text.");
  await draft.fill("/we");
  await expect(commandSelection).toHaveText(/^\/web, /);
  await draft.press("Enter");
  const searchChoice = page.getByRole("combobox", {
    name: "Websuche und Seitenabruf erlauben",
  });
  await expect(searchChoice).toBeFocused();
  await searchChoice.press("ArrowDown");
  await searchChoice.press("Enter");
  await expect.poll(() => frames[2]).toEqual({ type: "search", enabled: true });
  await draft.fill("/activity");
  await expect(commandSelection).toBeEmpty();
  await draft.fill("");
  await expect(draft).toHaveValue("");
  await expect(draft).toBeVisible();
  await expect(page.locator("#panel")).toBeHidden();
  await expect(page.locator("html")).not.toHaveAttribute("data-kit-dialog", "");
  expect(terminalFrames).toEqual([]);
  privateTargetAvailable = true;
  await draft.fill("/machine");
  await draft.press("Enter");
  await searchNativePicker(page, "Testmaschine");
  await page.keyboard.press("Enter");
  await expect
    .poll(() => frames.at(-1))
    .toEqual({ type: "placement", target: "machine:fixture" });
  await expect(transcript).toContainText(
    "Privates Testmodell. Wir treffen uns morgen.",
  );
  await draft.fill("/ssh");
  await draft.press("Enter");
  const identity = page.getByRole("region", {
    name: "SSH-Schlüssel dieser Unterhaltung",
  });
  await expect(identity.getByRole("textbox")).toHaveValue(
    "ssh-ed25519 fixture-public-key",
  );
  await identity.getByRole("checkbox", { name: /ECDSA/ }).check();
  await identity.getByRole("button", { name: "Fertig" }).click();
  await expect(
    page.getByRole("region", { name: "SSH-Schlüssel", exact: true }),
  ).toContainText("SSH-Schlüssel nicht verfügbar.");
  await page.keyboard.press("Escape");
  await expect(draft).toBeFocused();
  await draft.fill("/terminal");
  await draft.press("Enter");
  const shell = page.locator("#terminal");
  await expect(shell.locator("output")).toHaveText("Verbunden");
  await expect(shell.locator("textarea")).toBeFocused();
  await page.keyboard.type("ok");
  await page.keyboard.press("Enter");
  await expect
    .poll(() =>
      terminalFrames
        .filter(({ frame }) => frame.type === "input")
        .map(({ frame }) => Buffer.from(frame.data, "base64").toString())
        .join(""),
    )
    .toBe("ok\r");
  await shell.getByRole("button", { name: "Schließen" }).click();
  await expect(shell).toBeHidden();
  await expect.poll(() => terminalFrames.at(-1)?.frame.type).toBe("close");
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    page.getByRole("button", { name: "Dateien anhängen" }).click(),
  ]);
  await chooser.setFiles({
    name: "Anhang.txt",
    mimeType: "text/plain",
    buffer: Buffer.from("Nur im privaten Chat"),
  });
  await draft.press("Enter");
  await expect
    .poll(() => frames.at(-1))
    .toMatchObject({
      type: "question",
      text: "",
      file: {
        name: "Anhang.txt",
        data: Buffer.from("Nur im privaten Chat").toString("base64"),
      },
    });
  await expect(transcript).toContainText(
    "Privates Testmodell. Anhang empfangen.",
  );
  const framesBeforeGit = frames.length;
  for (const command of ["/repos", "/attach-repo", "/detach-repo"]) {
    await draft.fill(command);
    await draft.press("Enter");
    await expect(draft).toHaveValue(command);
  }
  expect(frames).toHaveLength(framesBeforeGit);
  await draft.fill("/close");
  await draft.press("Enter");
  await expect.poll(() => ended).toBe(true);
  await expect(page.locator("#accessible-transcript")).not.toContainText(
    "Wir treffen uns morgen.",
  );
  await expect(draft).toHaveValue(regular);
  await page.setViewportSize(desktop);
  await draft.fill("");
  expect((await chat()).messages).toHaveLength(9);
  expect(
    await page.evaluate(() => JSON.stringify([localStorage, sessionStorage])),
  ).not.toContain("Bitte kürzer.");

  const fork = { id, message: "attachment" };
  for (const invalid of [
    { ...fork, text: " ".repeat(100001) },
    { id, message: "bad" },
    { id, message: (await chat()).messages[0].id },
  ]) {
    expect((await call("branchConversation", invalid)).ok()).toBe(false);
  }
  expect(
    (await api("conversationBranches", { id })).conversationBranches,
  ).toHaveLength(1);
  const copy = (await api("branchConversation", fork)).branchConversation.id;
  expect((await keys(copy, true)).publicKey).not.toBe(primary.publicKey);
  const branch = (await api("conversation", { id: copy })).conversation;
  expect(branch.messages).toHaveLength(8);
  expect(branch.messages[0].id).not.toBe(fork.message);
  expect(branch.messages[0].content).toBe("lesen");
  const fileCopy = download.replace(id, copy);
  expect(await (await context.request.get(fileCopy)).text()).toBe(payload);
  const memory = (await api("shortChatMemory")).shortChatMemory;
  expect(memory.entries).toEqual([]);
  const save = {
    action: "save",
    revision: memory.revision,
    text: "Mein Kürzel ist ZF42",
  };
  const first = (await api("updateShortChatMemory", save))
    .updateShortChatMemory;
  expect(first.revision).toBe(save.revision + 1);
  expect(
    (
      await call("updateShortChatMemory", { ...save, text: "veraltet" })
    ).status(),
  ).toBe(400);
  const changed = (
    await api("branchConversation", { ...fork, text: "anders lesen" })
  ).branchConversation.id;
  await expect
    .poll(
      async () =>
        (await api("conversation", { id: changed })).conversation.messages
          .length,
    )
    .toBe(9);
  expect(requests.at(-1).messages[0]).toMatchObject({
    role: "system",
    content: expect.stringContaining("ZF42"),
  });
  expect(requests.at(-1).messages.at(-1).content[0].text).toBe("anders lesen");
  expect((await chat()).messages[1].content).toBe("lesen");
  await api("updateShortChatMemory", {
    action: "disable",
    revision: first.revision,
  });
  await api("submitInput", {
    ...input,
    id: "busy",
    agentId: copy,
    text: "warten",
  });
  await expect
    .poll(() => requests.at(-1).messages.at(-1).content)
    .toBe("warten");
  expect(JSON.stringify(requests.at(-1))).not.toContain("ZF42");
  expect((await api("agentRemovalBusy", { id: copy })).agentRemovalBusy).toBe(
    true,
  );
  expect(
    (await call("deleteConversation", { id: copy, stop: false })).status(),
  ).toBe(400);
  await api("deleteConversation", { id: copy, stop: true });
  expect((await context.request.get(fileCopy)).ok()).toBe(false);
  expect((await context.request.get(download)).ok()).toBe(true);
  expect(
    (await api("conversationBranches", { id: changed })).conversationBranches,
  ).toHaveLength(2);
  expect(
    (await call("deleteConversation", { id: "imported", stop: true })).ok(),
  ).toBe(false);
  const recentlyUnpinned = (await api("createConversation")).createConversation
    .id;
  await api("setConversationPinned", { id: recentlyUnpinned, pinned: true });
  await api("setConversationPinned", { id: recentlyUnpinned, pinned: false });
  await stop();
  const fixture = new DatabaseSync(file);
  try {
    fixture.exec("BEGIN IMMEDIATE");
    const count = fixture.prepare(
      "SELECT count(*) AS n FROM credential_records WHERE name LIKE ?",
    );
    expect(count.get("agent-ssh/" + copy + "/%").n).toBe(0);
    expect(count.get("agent-ssh/" + id + "/%").n).toBe(2);
    expect(
      fixture
        .prepare(
          "SELECT count(*) AS n FROM credential_records WHERE instr(ciphertext,'PRIVATE KEY')>0",
        )
        .get().n,
    ).toBe(0);

    for (const table of ["conversations", "work_queue", "transcript"]) {
      fixture
        .prepare("UPDATE " + table + " SET created_at=?")
        .run("2020-01-01 00:00:00.000000000+00:00");
    }
    // Activated legacy providers keep their original IDs. Chat removal works
    // even if the corresponding model connection is no longer available.
    fixture
      .prepare(
        "UPDATE conversations SET data=json_set(data,'$.providerId','legacy-provider') WHERE id IN (?,?)",
      )
      .run(changed, recentlyUnpinned);
    fixture.exec("COMMIT");
  } finally {
    fixture.close();
  }
  await start();
  await expect
    .poll(async () => (await call("conversation", { id: changed })).status())
    .toBe(400);
  expect((await call("conversation", { id: recentlyUnpinned })).ok()).toBe(
    true,
  );
  expect((await chat()).messages).toHaveLength(9);
  expect((await call("conversation", { id: "imported" })).ok()).toBe(true);
  expect((await context.request.get(download.replace(id, changed))).ok()).toBe(
    false,
  );
  const deletionPage = await context.newPage();
  await deletionPage.goto("/#/chats/" + recentlyUnpinned);
  await expect(deletionPage.locator("#draft")).toBeVisible();
  await chooseCommand(deletionPage, "Löschen");
  const closeDelete = deletionPage.getByRole("button", { name: "Schließen" });
  await expect(closeDelete).toBeVisible();
  const closeBounds = await closeDelete.boundingBox();
  expect(closeBounds.width).toBeGreaterThanOrEqual(40);
  expect(closeBounds.height).toBeGreaterThanOrEqual(40);
  await closeDelete.click({ position: { x: 4, y: 20 } });
  await expect(deletionPage.locator("#panel")).toBeHidden();
  expect((await call("conversation", { id: recentlyUnpinned })).ok()).toBe(
    true,
  );
  await chooseCommand(deletionPage, "Löschen");
  await deletionPage.getByRole("button", { name: "Endgültig löschen" }).click();
  await expect(deletionPage).toHaveURL(/#\/chats$/);
  expect((await call("conversation", { id: recentlyUnpinned })).status()).toBe(
    400,
  );
  await deletionPage.close();
  const sensitive = (await api("createConversation", { choice: secondModel }))
    .createConversation.id;
  const revoke = {
    ...input,
    agentId: sensitive,
    id: "before-revocation",
    text: "warten",
  };
  const former = requests.length;
  await api("submitInput", revoke);
  await expect.poll(() => requests.length).toBe(former + 1);
  await api("setModelPresetPolicy", {
    ...policy,
    revision: 1,
    presets: [model],
  });
  const suspended = async () =>
    (await api("conversation", { id: sensitive })).conversation;
  await expect
    .poll(async () => (await suspended()).agentInputs[0]?.status)
    .toBe("blocked");
  expect((await suspended()).messages).toHaveLength(1);
  expect((await call("resumeInputs", { agentId: sensitive })).ok()).toBe(false);
  expect((await call("submitInput", { ...revoke, id: "forbidden" })).ok()).toBe(
    false,
  );
  expect(requests.length).toBe(former + 1);
  await api("setModelPresetPolicy", { ...policy, revision: 2 });
  await api("setConversationModel", {
    agentId: sensitive,
    choice: model,
    role: "main",
  });
  await api("resumeInputs", { agentId: sensitive });
  await expect
    .poll(async () => (await suspended()).messages.length, { timeout: 10000 })
    .toBe(2);
  expect(requests.at(-1).model).toBe(model.modelId);
  expect(
    (await suspended()).messages.filter((m) => m.role === "user"),
  ).toHaveLength(1);
  const humanizer = { choice: secondModel };
  expect(
    (
      await call("setHumanizer", { choice: { ...model, modelId: "unknown" } })
    ).ok(),
  ).toBe(false);
  expect((await api("privateChatSettings")).choice).toEqual({});
  expect((await call("savePrivateChatSettings", { choice: model })).ok()).toBe(
    false,
  );
  await api("setHumanizer", humanizer);
  expect((await api("humanizerSettings")).choice).toEqual({
    modelId: secondModel.modelId,
    providerId: "native",
  });
  const countTools = requests.length;
  const workersBeforeDelivery = workerPids();
  await api("submitInput", {
    ...input,
    id: "deliver",
    text: "Nutze den Humanizer. Gib mir das Ergebnis als Datei.",
  });
  await expect
    .poll(async () => (await chat()).messages[0]?.attachments?.[0]?.name, {
      timeout: 13000,
    })
    .toBe("Brief.txt");
  await expect.poll(() => requests.length).toBe(countTools + 5);
  const during = await chat();
  expect(during.agent.status).toBe("running");
  const delivered = during.messages[0];
  const activities = during.messages
    .slice(0, 3)
    .reverse()
    .flatMap((m) => m.activities);
  expect(activities.map((a) => a.name)).toEqual([
    "review",
    "humanize_text",
    "deliver_file",
  ]);
  expect(JSON.stringify(activities)).not.toContain("test passage");
  expect(JSON.stringify(activities)).not.toContain("Überarbeiteter Text");
  const calls = requests.slice(countTools);
  expect(calls).toHaveLength(5);
  expect(calls[0].tools.map((t) => t.function.name)).toEqual([
    "deliver_file",
    "humanize_text",
    "web_search",
    "web_fetch",
    "run_shell",
  ]);
  expect(calls[1]).toMatchObject({
    model: secondModel.modelId,
    reasoning_effort: "low",
  });
  expect(calls[1]).not.toHaveProperty("tools");
  expect(JSON.stringify(calls[1])).not.toContain("test passage");
  expect(calls[2].model).toBe(secondModel.modelId);
  expect(calls[2].messages.map((m) => m.role)).toEqual(["system", "user"]);
  expect(calls[2].messages.at(-1).content).toBe("test passage");
  expect(calls[2]).not.toHaveProperty("tools");
  expect(calls[4].messages.at(-1).tool_call_id).toBe("call-deliver_file");
  expect(workerPids()).toEqual(workersBeforeDelivery);
  const deliveredUrl =
    "/attachments/" + id + "/" + delivered.attachments[0].id + "?download=1";
  expect(await (await context.request.get(deliveredUrl)).text()).toBe(
    "Überarbeiteter Text",
  );
  await api("stopAgent", { agentId: id });
  await stop();
  await start();
  expect((await chat()).agent.status).toBe("stopped");
  expect(await (await context.request.get(deliveredUrl)).text()).toBe(
    "Überarbeiteter Text",
  );
  await api("submitInput", {
    ...input,
    agentId: sensitive,
    id: "undeclared",
    text: "Fehlerhafte Funktion",
  });
  await expect
    .poll(async () => (await suspended()).messages.length, { timeout: 10000 })
    .toBe(4);
  expect(requests.length).toBe(countTools + 7);
  expect(requests.at(-1).tools.map((t) => t.function.name)).toEqual([
    "deliver_file",
    "web_search",
    "web_fetch",
    "run_shell",
  ]);
  expect(requests.at(-2)).toEqual(requests.at(-1));
  expect(JSON.stringify(requests.slice(countTools + 5))).not.toContain(
    "nicht freigegeben",
  );
  const measured = await report();
  expect(measured.filter((r) => r.purpose === "humanizer")).toEqual([
    expect.objectContaining({
      modelId: secondModel.modelId,
      requestCount: 1,
      unknownTokenCounts: 1,
      unknownPrices: 1,
    }),
  ]);
  expect(JSON.stringify(measured)).not.toContain("hidden usage field");
  await api("submitInput", { ...input, id: "zip", text: "Bitte als ZIP." });
  const latestFile = async () => (await chat()).messages[0]?.attachments?.[0];
  await expect.poll(latestFile, { timeout: 13000 }).toMatchObject({
    name: "Arbeit.zip",
    mimeType: "application/zip",
  });
  const zip = await latestFile();
  const zipUrl = "/attachments/" + id + "/" + zip.id + "?download=1";
  const zipDownload = await context.request.get(zipUrl);
  expect(zipDownload.headers()["content-disposition"]).toContain("Arbeit.zip");
  const zipBytes = await zipDownload.body();
  const zipReceipt = (await chat()).messages[0].activities[0];
  expect(JSON.parse(zipReceipt.arguments)).toEqual({
    name: zip.name,
    size: zipBytes.length,
  });
  execFileSync(
    "python3",
    [
      "-c",
      [
        "import io,sys,zipfile",
        "z=zipfile.ZipFile(io.BytesIO(sys.stdin.buffer.read()))",
        'assert z.namelist()==["paper.tex","daten/März.csv"]',
        'assert z.read("paper.tex").decode()=="Übersicht"',
        'assert z.read("daten/März.csv")==b"x,y\\n1,2\\n"',
      ].join("\n"),
    ],
    { input: zipBytes },
  );
  await api("stopAgent", { agentId: id });
  await stop();
  await start();
  expect(await (await context.request.get(zipUrl)).body()).toEqual(zipBytes);
  const refusal = (await api("createConversation")).createConversation.id;
  await api("setConversationModel", {
    agentId: refusal,
    role: "approver",
    choice: { ...secondModel, reasoningLevel: "medium" },
  });
  const beforeReview = requests.length;
  await api("submitInput", {
    ...input,
    agentId: refusal,
    id: "deny",
    text: "Nutze den Humanizer. Ablehnung testen.",
  });
  await expect
    .poll(
      async () =>
        (await api("conversation", { id: refusal })).conversation.agent.status,
    )
    .toBe("idle");
  expect(requests.length).toBe(beforeReview + 3);
  expect(requests[beforeReview + 1]).toMatchObject({
    model: secondModel.modelId,
    reasoning_effort: "medium",
  });
  const refusalMessages = (await api("conversation", { id: refusal }))
    .conversation.messages;
  expect(refusalMessages[0].content).toBe("Andere Teile erledigt.");
  expect(refusalMessages.flatMap((m) => m.activities ?? [])).toContainEqual(
    expect.objectContaining({ name: "review", content: "denied" }),
  );
  expect(JSON.parse(requests.at(-1).messages.at(-1).content).error).toContain(
    "Humanizer nicht freigegeben",
  );
  const beforeFailure = requests.length;
  await api("submitInput", {
    ...input,
    agentId: refusal,
    id: "humanizer-offline",
    text: "Nutze den Humanizer. Verbindungsfehler testen.",
  });
  await expect
    .poll(
      async () =>
        (await api("conversation", { id: refusal })).conversation.messages[0]
          ?.id,
    )
    .not.toBe(refusalMessages[0].id);
  await expect
    .poll(
      async () =>
        (await api("conversation", { id: refusal })).conversation.agent.status,
    )
    .toBe("idle");
  expect(requests.slice(beforeFailure)).toHaveLength(4);
  expect(requests[beforeFailure + 2].messages.at(-1).content).toBe(
    "failure passage",
  );
  expect(
    JSON.parse(requests.at(-1).messages.at(-1).content).error,
  ).toBeTruthy();
  await api("setHumanizer", { choice: {} });
  // Large text attachments must stay out of the model request.
  const length = 11 * 1024 * 1024;
  const large = Buffer.alloc(length, 65);
  expect(
    (
      await context.request.post(
        "/attachments/" + sensitive + "/large?name=example.txt",
        {
          headers: { Origin: baseURL },
          data: large,
        },
      )
    ).ok(),
  ).toBe(true);
  await api("submitInput", {
    ...input,
    agentId: sensitive,
    id: "large",
    text: "Datei prüfen",
    attachmentIds: ["large"],
  });
  await expect
    .poll(async () => (await suspended()).messages.length, { timeout: 15000 })
    .toBe(6);
  const largeParts = requests.at(-1).messages.at(-1).content;
  expect(JSON.stringify(largeParts).length).toBeLessThan(512);
  expect(JSON.parse(largeParts.at(-1).text)).toEqual({
    filename: "example.txt",
    size: length,
    mime_type: "text/plain",
    vm_path: "$ZENTRALE_INPUTS/1/example.txt",
  });
  const historyId = "history-overflow";
  const goalObjective =
    "Vergleiche fünf Messreihen mit der Referenz. Dokumentiere den Aufbau, die Ausgangswerte und alle Abweichungen. Prüfe, welche Ergebnisse sich wiederholen, und halte die Belege zusammen mit den noch offenen Fragen fest.";
  const historyFixture = new DatabaseSync(file);
  historyFixture.exec("BEGIN");
  historyFixture
    .prepare("INSERT INTO conversations(kind,id,data) VALUES ('agent',?,?)")
    .run(
      historyId,
      JSON.stringify({
        id: historyId,
        role: "main",
        chatOwnerId: "initial-admin",
        name: "Langer Testverlauf",
      }),
    );
  const seedMessage = historyFixture.prepare(
    "INSERT INTO transcript(kind,id,parent_id,data) VALUES ('message',?,?,?)",
  );
  for (let n = 0; n < 225; n++) {
    const message = `history-${String(n).padStart(3, "0")}`;
    seedMessage.run(
      message,
      historyId,
      JSON.stringify({
        id: message,
        agentId: historyId,
        role: n >= 119 && n <= 130 ? "tool" : n % 2 ? "assistant" : "user",
        content: `Messwert aus Nachricht ${n}`,
      }),
    );
  }
  historyFixture
    .prepare(
      "INSERT INTO work_queue(kind,id,parent_id,data) VALUES ('goal',?,?,?)",
    )
    .run(
      "history-goal",
      historyId,
      JSON.stringify({
        id: "history-goal",
        objective: goalObjective,
        status: "paused",
      }),
    );
  historyFixture.exec("COMMIT");
  historyFixture.close();
  const olderRequest = (req) =>
    req.method() === "POST" &&
    req.url().endsWith("/api") &&
    req.postDataJSON()?.query === "recentMessages" &&
    req.postDataJSON().variables.id === historyId;
  const pageSizes = [];
  const recordOlder = async (res) => {
    if (olderRequest(res.request())) {
      pageSizes.push((await res.json()).messages.length);
    }
  };
  page.on("response", recordOlder);
  await page.goto(`/#/chats/${historyId}`);
  await expect(
    page.getByRole("list", { name: "Unterhaltungsverlauf" }),
  ).toContainText("Messwert aus Nachricht 224", { timeout: 30000 });
  expect(pageSizes).toEqual([]);
  const details = page.locator("#chat-status");
  await expect(async () => {
    if (!(await details.isVisible())) await page.mouse.click(700, 88);
    await expect(details).toBeVisible({ timeout: 500 });
  }).toPass({ timeout: 15000 });
  await expect(details.getByText(goalObjective, { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Schließen", exact: true }).click();
  await page.mouse.move(700, 410);
  await page.mouse.wheel(0, -25000);
  await expect.poll(() => pageSizes, { timeout: 15000 }).toEqual([100]);
  // The added page must stay above the viewport. It must not immediately
  // trigger another page as if the reader had jumped back to the top.
  await page.evaluate(
    () =>
      new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(resolve)),
      ),
  );
  expect(pageSizes).toEqual([100]);
  await page.mouse.wheel(0, -25000);
  await expect.poll(() => pageSizes, { timeout: 15000 }).toEqual([100, 25]);
  page.off("response", recordOlder);

  // Aborting HTTP must not strand a write that finishes after the client
  // disconnects. Hold the write lock until that exact request has aborted.
  const interruptedInput = {
    agentId: historyId,
    id: "aborted-first-submit",
    mode: "steer",
    text: "Nachricht trotz Verbindungsabbruch",
  };
  const disconnectedRequest = page.waitForRequest(
    (req) =>
      req.url().endsWith("/api") &&
      req.method() === "POST" &&
      req.postDataJSON()?.variables?.id === interruptedInput.id,
  );
  const writeLock = new DatabaseSync(file);
  try {
    writeLock.exec("BEGIN IMMEDIATE");
    const outcome = page.evaluate(async (variables) => {
      const controller = new AbortController();
      const timer = setTimeout(() => controller.abort(), 300);
      try {
        await fetch("/api", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ query: "submitInput", variables }),
          signal: controller.signal,
        });
        return "response";
      } catch (error) {
        return error.name;
      } finally {
        clearTimeout(timer);
      }
    }, interruptedInput);
    await disconnectedRequest;
    expect(await outcome).toBe("AbortError");
    writeLock.exec("COMMIT");
  } finally {
    writeLock.close();
  }
  await expect
    .poll(
      async () =>
        (await api("conversation", { id: historyId })).conversation.messages[0]
          ?.role,
      { timeout: 15000 },
    )
    .toBe("assistant");

  const source = "imported";
  const originalChat = await api("conversation", { id: source });
  expect(originalChat.conversation.imported).toBe(true);
  expect(originalChat.conversation.agent.requireVpn).toBe(true);
  // This fixture has no VPN. The rejected send above left the source intact.
  // Allow the browser to exercise the direct-route case on the same history.
  const importedFixture = new DatabaseSync(file);
  importedFixture
    .prepare(
      "UPDATE conversations SET data=json_set(data,'$.requireVpn',json('false')) WHERE kind='agent' AND id=?",
    )
    .run(source);
  importedFixture.close();
  const previous = requests.length;
  expect(
    (
      await call("submitInput", {
        agentId: source,
        id: "invalid-first",
        text: "Darf nicht abgeschickt werden",
        mode: "steer",
        attachmentIds: ["missing"],
      })
    ).ok(),
  ).toBe(false);
  expect(
    (await api("conversation", { id: source })).conversation.imported,
  ).toBe(true);
  expect(requests).toHaveLength(previous);

  await page.goto("about:blank");
  events.length = 0;
  await page.goto("/#/chats/imported");
  await expect(page.locator("canvas")).toBeVisible({ timeout: 30000 });
  await expect
    .poll(
      () =>
        events.some((e) => e.result?.data?.conversation?.agent?.id === source),
      { timeout: 15000 },
    )
    .toBe(true);
  await expect(draft).toBeVisible();
  expect(requests).toHaveLength(previous);
  const [firstUpload] = await Promise.all([
    page.waitForEvent("filechooser"),
    page.getByRole("button", { name: "Dateien anhängen" }).click(),
  ]);
  await firstUpload.setFiles({
    name: "neu.txt",
    mimeType: "text/plain",
    buffer: Buffer.from("neuer Anhang"),
  });
  const firstSubmission = page.waitForRequest(
    (req) =>
      req.url().endsWith("/api") &&
      req.method() === "POST" &&
      req.postDataJSON()?.query === "submitInput" &&
      req.postDataJSON().variables.agentId === source,
  );
  await draft.fill("Weiter im Chat");
  await draft.press("Enter");
  const { variables: continuedInput } = (await firstSubmission).postDataJSON();
  expect(continuedInput.attachmentIds).toHaveLength(1);
  await expect(page).not.toHaveURL(/chats\/imported$/);
  await expect(draft).toBeVisible();
  const resumed = page.url().split("/").at(-1);
  const dialogue = async () =>
    (await api("conversation", { id: resumed })).conversation;
  await expect.poll(async () => (await dialogue()).messages.length).toBe(3);
  const copied = await dialogue();
  expect(copied.imported).toBe(false);
  expect(copied.agent).toMatchObject({ name: "Historie", chatPinned: true });
  expect(copied.permission).toBe("owner");
  const oldMessage = copied.messages.find(
    (m) => m.content === "vor dem Import",
  );
  expect(oldMessage).toMatchObject({
    role: "user",
    activities: [{ name: "exec", content: "test" }],
    attachments: [{ id: "from-legacy", name: "alt.txt" }],
    changes: [{ path: "draft.txt", patch: "+some old work" }],
  });
  const newMessage = copied.messages.find((m) => m.id === continuedInput.id);
  expect(newMessage).toMatchObject({
    role: "user",
    content: "Weiter im Chat",
    attachments: [{ id: continuedInput.attachmentIds[0], name: "neu.txt" }],
  });
  expect(copied.agentInputs).toMatchObject([
    { status: "paused", text: "Wartende alte Eingabe" },
  ]);
  expect(
    await (
      await context.request.get(
        `/attachments/${resumed}/from-legacy?download=1`,
      )
    ).text(),
  ).toBe("alt");
  expect(oldMessage.id).not.toBe("a");
  expect(JSON.stringify(oldMessage)).not.toContain("wire");
  expect(requests).toHaveLength(previous + 1);
  expect(requests.at(-1).messages.find((m) => m.role === "user").content).toBe(
    "vor dem Import",
  );
  expect((await api("submitInput", continuedInput)).submitInput).toEqual({
    id: continuedInput.id,
    agentId: source,
  });
  expect(await dialogue()).toEqual(copied);
  expect(requests).toHaveLength(previous + 1);
  expect(
    (await api("conversation", { id: source })).conversation.agent.id,
  ).toBe(resumed);
  expect(await directoryIds()).not.toContain(source);
  await api("resumeInputs", { agentId: resumed });
  await expect.poll(async () => (await dialogue()).messages.length).toBe(5);
  expect(requests.at(-1).messages.at(-1).content).toBe("Wartende alte Eingabe");

  // Leave room for tool declarations while still capping the reply allowance.
  const personalTokenLimit = 6000;
  const other = await api("saveUser", {
    input: {
      username: "bob",
      name: "Bob",
      role: "user",
      monthlyTokenLimit: personalTokenLimit,
      monthlyCostLimit: 0,
    },
    password,
  });
  expect(other.saveUser.id).toBeTruthy();
  const grant = (targets) =>
    call("setTargetGrants", { id: other.saveUser.id, targets });
  expect((await grant(["machine:shared", "machine:vm-fixture"])).ok()).toBe(
    true,
  );
  expect((await grant(["machine:personal"])).ok()).toBe(false);
  expect((await api("grants", { id: other.saveUser.id })).grants).toEqual([
    "machine:shared",
    "machine:vm-fixture",
  ]);
  await page.goto("/#/chats/two");
  const importedProject = async () =>
    (await api("conversation", { id: "two" })).conversation;
  expect(await importedProject()).toMatchObject({
    imported: true,
    agent: { id: "two", projectId: "shared" },
  });
  // Hash navigation can finish while the previous chat still owns the draft.
  // The API response alone does not mean GPUI has switched the composer.
  await expect(draft).toHaveAttribute("data-conversation", "two");
  await command("/pin");
  await expect
    .poll(async () => (await importedProject()).agent.chatPinned)
    .toBe(true);
  await expect
    .poll(async () =>
      (await api("sidebar")).chats.find((row) => row.id === "two"),
    )
    .toMatchObject({ chatPinned: true });
  await command("/rename");
  await rename.getByRole("textbox", { name: "Name" }).fill("Altes Projekt");
  await rename.getByRole("button", { name: "Speichern" }).click();
  await expect.poll(importedProject).toMatchObject({
    imported: true,
    agent: { id: "two", name: "Altes Projekt" },
  });
  await expect(rename).toBeHidden();
  await command("/pin");
  await expect
    .poll(async () => (await importedProject()).agent.chatPinned)
    .toBe(false);
  const beforeImportCommand = requests.length;
  await command("/attach-repo");
  await expect(page).not.toHaveURL(/chats\/two$/);
  await expect(repoPicker).toBeVisible();
  await searchNativePicker(page, ssh);
  await expect(activeOption).toHaveText(ssh);
  await page.keyboard.press("Escape");
  const activated = await importedProject();
  expect(activated).toMatchObject({
    imported: false,
    messages: [{ role: "user", content: "Aus dem früheren Projekt" }],
    agent: { name: "Altes Projekt" },
  });
  expect(activated.agent.id).not.toBe("two");
  expect(requests).toHaveLength(beforeImportCommand);
  expect(
    (await api("continueConversation", { id: "two" })).continueConversation.id,
  ).toBe(activated.agent.id);
  await api("setConversationShare", {
    id: "one",
    username: "bob",
    permission: "reader",
    related: false,
  });
  expect(
    (await api("conversationShares", { id: "one" })).conversationShares[0]
      .username,
  ).toBe("bob");
  const projectFile = await context.request.post(
    "/attachments/one/project-first-file?name=plan.txt",
    { data: Buffer.from("Plan"), headers: { Origin: baseURL } },
  );
  expect(projectFile.ok()).toBe(true);
  expect((await projectFile.json()).projectId).toBe("shared");
  await api("submitInput", {
    id: "project-first",
    agentId: "one",
    text: "Weiter mit dem früheren Projekt",
    mode: "steer",
    attachmentIds: ["project-first-file"],
  });
  const continuedProject = async () =>
    (await api("conversation", { id: "one" })).conversation;
  await expect
    .poll(async () => (await continuedProject()).messages[0]?.role)
    .toBe("assistant");
  const projectContinuation = (await continuedProject()).agent.id;
  expect(projectContinuation).not.toBe("one");
  expect(
    await (
      await context.request.get(
        `/attachments/${projectContinuation}/project-first-file?download=1`,
      )
    ).text(),
  ).toBe("Plan");
  const personalServers = async () =>
    (await api("personalProviders", { ownerId: "initial-admin" }))
      .personalProviders;
  const [binding] = await personalServers();
  expect(binding.hasKey).toBe(false);
  await api("savePersonalProvider", { ...binding, key: "own-fixture-key" });
  expect((await personalServers())[0].hasKey).toBe(true);
  expect(JSON.stringify(await personalServers())).not.toContain(
    "own-fixture-key",
  );
  const shareInput = {
    name: "Teamdokumente",
    endpoint: "https://127.0.0.1:1",
    token: "domainshare-fixture-token",
    access: "allow",
    accounts: ["initial-admin"],
  };
  const share = (await api("saveDomainShare", { input: shareInput }))
    .saveDomainShare.id;
  const listing = await api("domainShares");
  expect(listing.domainShares).toEqual([
    expect.objectContaining({
      id: share,
      name: shareInput.name,
      tokenSet: true,
      restricted: true,
    }),
  ]);
  expect(JSON.stringify(listing)).not.toContain(shareInput.token);
  expect(readFileSync(file).includes(shareInput.token)).toBe(false);
  expect(
    (
      await call("saveDomainShare", {
        input: {
          ...shareInput,
          id: share,
          token: "",
          endpoint: "https://127.0.0.1:2",
        },
      })
    ).ok(),
  ).toBe(false);
  await api("saveDomainShare", {
    input: { ...shareInput, id: share, token: "" },
  });
  const shareChat = (
    await api("createConversation", { target: "", network: "direct" })
  ).createConversation.id;
  await api("submitInput", {
    ...input,
    agentId: shareChat,
    id: "share-test",
    text: "Dateifreigaben im Test auflisten",
  });
  await expect
    .poll(
      async () =>
        (await api("conversation", { id: shareChat })).conversation.messages[0]
          ?.content,
    )
    .toBe("Teamdokumente");
  expect(
    requests
      .at(-1)
      .tools.map((tool) => tool.function.name)
      .filter((name) => name.startsWith("share_")),
  ).toEqual([
    "share_list",
    "share_directory",
    "share_search",
    "share_read",
    "share_download",
  ]);
  expect(JSON.stringify(requests.at(-1))).not.toContain(shareInput.token);
  await api("submitInput", {
    ...input,
    agentId: shareChat,
    id: "long-tool-test",
    text: longToolPrompt,
  });
  const shareMessages = async () =>
    (await api("conversation", { id: shareChat })).conversation.messages;
  await expect
    .poll(async () => (await shareMessages())[0]?.content, { timeout: 30_000 })
    .toBe("Antwort mit den vorhandenen Ergebnissen");
  const closingRequest = requests.at(-1);
  expect(closingRequest.tool_choice).not.toBe("none");
  expect(closingRequest.tools.map((tool) => tool.function.name)).toContain(
    "share_search",
  );
  expect(
    closingRequest.messages.filter((message) =>
      message.tool_call_id?.startsWith("share-probe-"),
    ),
  ).toHaveLength(toolProbeCalls);
  const searchActivity = (await shareMessages()).find(
    (message) => message.toolName === "share_search",
  ).activities[0];
  expect(searchActivity.success).toBe(false);
  expect(JSON.parse(searchActivity.arguments)).toEqual({
    shareId: share,
    query: "Auftrag Köln",
  });
  const largeFile = {
    id: "delivered-test-large",
    agentId: shareChat,
    projectId: "",
    name: "large.bin",
    mimeType: "application/octet-stream",
    size: 32 * 1024 * 1024 + 3,
  };
  const fixtureDb = new DatabaseSync(file);
  fixtureDb
    .prepare(
      "INSERT INTO attachments(agent_id,project_id,id,metadata,bytes) VALUES (?,'',?,?,zeroblob(?))",
    )
    .run(shareChat, largeFile.id, JSON.stringify(largeFile), largeFile.size);
  fixtureDb
    .prepare(
      "INSERT INTO transcript(kind,id,parent_id,data,created_at) VALUES ('message',?,?,?,?)",
    )
    .run(
      "large-share-delivery",
      shareChat,
      JSON.stringify({
        id: "large-share-delivery",
        agentId: shareChat,
        role: "tool",
        attachments: [largeFile],
      }),
      "2026-01-01 00:00:00.000000000+00:00",
    );
  fixtureDb.close();
  const largeUrl = `/attachments/${shareChat}/${largeFile.id}?download=1`;
  const largeDownload = await context.request.get(largeUrl);
  expect(largeDownload.ok()).toBe(true);
  expect(largeDownload.headers()["content-length"]).toBe(
    String(largeFile.size),
  );
  expect(largeDownload.headers()["content-disposition"]).toContain(
    'filename="large.bin"',
  );
  expect((await largeDownload.body()).length).toBe(largeFile.size);
  await largeDownload.dispose();
  const shareExport = await context.request.get(
    `/transcript-export/${shareChat}`,
  );
  const shareSnapshot = await shareExport.json();
  expect(
    Buffer.from(shareSnapshot.attachments[shareChat][largeFile.id], "base64")
      .length,
  ).toBe(largeFile.size);
  await shareExport.dispose();
  await api("deleteDomainShare", { id: share });
  expect((await api("domainShares")).domainShares).toEqual([]);
  await api("logout");
  expect((await context.request.get(largeUrl)).status()).toBe(401);
  expect((await call("conversation", { id })).status()).toBe(401);
  await api("login", { username: "bob", password });
  expect((await context.request.get(largeUrl)).ok()).toBe(false);
  expect((await call("domainShares")).ok()).toBe(false);
  expect((await call("saveDomainShare", { input: shareInput })).ok()).toBe(
    false,
  );
  expect((await personalServers())[0].hasKey).toBe(false);
  expect(
    (
      await call("savePersonalProvider", { ...binding, key: "bad\nheader" })
    ).ok(),
  ).toBe(false);
  expect(
    (
      await call("savePersonalProvider", {
        ...binding,
        destination: "wrong",
        key: "x",
      })
    ).ok(),
  ).toBe(false);
  expect((await call("modelServer")).ok()).toBe(false);
  for (const q of ["refreshModels", "testProvider", "saveModelMetadata"]) {
    expect(
      (await call(q, { providerId: "native", modelId: "fixture" })).ok(),
    ).toBe(false);
  }
  expect((await call("saveModelServer", {})).ok()).toBe(false);
  for (const agentId of ["one", source]) {
    expect(
      (
        await call("submitInput", {
          agentId,
          id: "forbidden-continuation",
          text: "Ohne Schreibrecht",
          mode: "steer",
        })
      ).ok(),
    ).toBe(false);
  }
  expect((await call("continueConversation", { id: "one" })).ok()).toBe(false);
  expect((await call("conversation", { id: resumed })).ok()).toBe(false);
  expect((await call("conversation", { id: projectContinuation })).ok()).toBe(
    false,
  );
  expect((await call("usageReport", range)).ok()).toBe(false);
  expect((await call("usageSummary", { id })).ok()).toBe(false);
  expect((await call("setHumanizer", humanizer)).ok()).toBe(false);
  expect((await context.request.get(deliveredUrl)).ok()).toBe(false);
  expect((await api("shortChatMemory")).shortChatMemory.entries).toEqual([]);
  expect((await call("deleteConversation", { id, stop: true })).ok()).toBe(
    false,
  );
  expect((await api("sidebar")).chats.map((c) => c.id)).toEqual(["one"]);
  expect((await api("conversation", { id: "one" })).conversation).toMatchObject(
    {
      agent: { id: "one" },
      imported: true,
      permission: "reader",
      messages: [],
    },
  );
  expect((await call("conversation", { id: "two" })).ok()).toBe(false);
  expect(
    (await call("setConversationPinned", { id: "one", pinned: true })).ok(),
  ).toBe(false);
  expect(
    (
      await call("renameAgent", { agentId: "one", name: "Ohne Schreibrecht" })
    ).ok(),
  ).toBe(false);
  expect((await context.request.get(download)).ok()).toBe(false);
  expect((await context.request.get(archive)).ok()).toBe(false);
  expect((await upload(payload, other.saveUser.id)).ok()).toBe(false);
  expect((await call("conversation", { id })).status()).toBe(400);
  expect(
    (await call("conversationKeys", { id, compatible: true })).status(),
  ).toBe(400);
  expect((await call("users")).status()).toBe(400);
  expect((await call("submitInput", input)).status()).toBe(400);
  expect(
    (await call("setModelPresetPolicy", { ...policy, revision: 1 })).ok(),
  ).toBe(false);
  expect(
    (
      await call("setPersonalModelDefaults", {
        defaults: { main: { ...model, modelId: "other" } },
      })
    ).ok(),
  ).toBe(false);
  // A migrated release from an unavailable transport must not break personal defaults.
  await stop();
  const mixed = new DatabaseSync(file);
  try {
    mixed.exec(
      "INSERT INTO released_models VALUES('imported','unavailable','default',999)",
    );
  } finally {
    mixed.close();
  }
  await start();
  const personalChoices = (await api("modelPresetPolicy", { personal: true }))
    .modelPresetPolicy.presets;
  expect(personalChoices).toEqual((await api("releasedModels")).choices);
  expect(personalChoices.every((m) => m.providerId === "native")).toBe(true);
  expect(
    (
      await call("setPersonalModelDefaults", {
        defaults: { main: { providerId: "imported", modelId: "unavailable" } },
      })
    ).ok(),
  ).toBe(false);
  await api("setPersonalModelDefaults", {
    defaults: { main: { ...secondModel, reasoningLevel: "low" } },
  });
  const personal = (await api("createConversation")).createConversation.id;
  expect(await placement(personal)).toEqual(["vm-fixture"]);
  expect(
    (
      await call("setConversationTarget", {
        id: personal,
        target: "machine:personal",
      })
    ).ok(),
  ).toBe(false);
  expect(
    (await call("setConversationRepository", { id: "one", url: https })).ok(),
  ).toBe(false);
  expect(
    (await api("conversationModels", { id: personal })).conversationModels.main,
  ).toMatchObject({ ...secondModel, reasoningLevel: "low" });
  const countBefore = requests.length;
  await api("submitInput", {
    ...input,
    id: "limited",
    agentId: personal,
    text: "Budgettest",
  });
  const limited = async () =>
    (await api("conversation", { id: personal })).conversation;
  await expect
    .poll(async () => (await limited()).messages[0]?.role)
    .toBe("assistant");
  expect(requests.at(-1).max_completion_tokens).toBeGreaterThan(0);
  expect(requests.at(-1).max_completion_tokens).toBeLessThan(4096);
  await api("submitInput", {
    ...input,
    id: "over-budget",
    agentId: personal,
    text: "x".repeat(personalTokenLimit),
  });
  await expect
    .poll(async () => (await limited()).agentInputs[0]?.status)
    .toBe("blocked");
  expect(requests.length).toBe(countBefore + 1);
  expect((await limited()).agent.error).toContain("Tokenlimit");
  expect(routes.at(-1)).toBe("first");
  const ownUsage = await api("myUsageReport", {
    ...range,
    userId: "initial-admin",
  });
  expect(ownUsage.users.map((user) => user.username)).toEqual(["bob"]);
  expect(ownUsage.usageReport).toEqual([
    expect.objectContaining({
      userId: other.saveUser.id,
      modelId: secondModel.modelId,
      requestCount: 1,
    }),
  ]);
  await page.close();
  await stop();
  {
    await start(true);
    await api("setup", {
      username: "admin",
      password,
      identity: { name: "Test", email: "test@example.test" },
    });
    await installWorker();
    const setup = await context.newPage();
    setup.on("pageerror", (error) => errors.push(error.message));
    await setup.setViewportSize({ width: 1207, height: 712 });
    await openHome(setup);
    const url = setup.locator('[name="url"]');
    await chooseCommand(setup, "Modellserver");
    const addProvider = setup.getByRole("button", {
      name: "Anbieter hinzufügen",
    });
    await addProvider.click();
    const presets = setup.locator('select[name="preset"]');
    await expect(presets.locator("option")).toHaveText([
      "OpenAI",
      "OpenRouter",
      "RedPill",
      "NEAR AI",
      "Privatemode",
      "Tinfoil",
      "Venice",
      "Chutes",
    ]);
    await presets.selectOption({ label: "OpenRouter" });
    await setup.getByRole("button", { name: "Im Browser anmelden" }).click();
    const authorize = setup.getByRole("link", { name: "Anmeldung öffnen" });
    await expect(authorize).toBeVisible();
    const authUrl = new URL(await authorize.getAttribute("href"));
    expect(authUrl.origin).toBe("https://openrouter.ai");
    expect(authUrl.searchParams.get("code_challenge_method")).toBe("S256");
    expect(authUrl.searchParams.get("code_challenge")).toMatch(
      /^[a-zA-Z0-9_-]{43}$/,
    );
    const state = authUrl.searchParams.get("state");
    const callback = new URL(authUrl.searchParams.get("callback_url"));
    expect(callback.origin).toBe(baseURL);
    callback.searchParams.set("state", state);
    callback.searchParams.set("error", "access_denied");
    // Neither the public state nor an unrelated browser can complete the login.
    await fetch(callback, {
      headers: { Cookie: `zentrale_provider_flow=${state}` },
    });
    expect(
      (await api("finishProviderLogin", { id: state })).finishProviderLogin,
    ).toBeNull();
    await context.request.get(callback.href);
    await expect(
      setup.getByText("Die Anbieter-Anmeldung wurde abgebrochen."),
    ).toBeVisible();
    expect((await call("finishProviderLogin", { id: state })).status()).toBe(
      400,
    );
    await setup.getByRole("button", { name: "Schließen", exact: true }).click();
    await chooseCommand(setup, "Modellserver");
    await addProvider.click();
    await presets.selectOption({ label: "RedPill" });
    await expect(url).toHaveCount(0);
    await expect(setup.locator('[name="model"]')).toHaveCount(0);
    await setup.locator('[name="key"]').fill("preset-token");
    const refresh = (request) =>
      request.method() === "POST" &&
      request.postDataJSON()?.query === "refreshModels";
    await setup.route("**/api", (route) =>
      refresh(route.request())
        ? route.fulfill({ json: { refreshModels: true } })
        : route.fallback(),
    );
    const requested = setup.waitForRequest(
      (request) => request.url().endsWith("/api") && refresh(request),
    );
    await setup.getByRole("button", { name: "Verbinden", exact: true }).click();
    expect((await requested).postDataJSON().variables.providerId).toBe(
      "native",
    );
    await expect(
      setup.getByRole("button", { name: "Modellfreigaben" }),
    ).toBeVisible();
    const preset = (await api("modelServer")).modelServer;
    expect(preset).toMatchObject({
      kind: "redpill",
      url: "https://api.redpill.ai/v1/chat/completions",
      model: "",
      hasKey: true,
    });
    expect((await api("releasedModels")).choices).toEqual([]);
    await api("saveModelServer", { ...preset, disconnect: true });
    await setup.getByRole("button", { name: "Schließen", exact: true }).click();
    await setup.unroute("**/api");
    await chooseCommand(setup, "Modellserver");
    await addProvider.click();
    await setup.getByRole("button", { name: "Eigener Endpunkt" }).click();
    await expect(url).toBeVisible();
    await setup.setViewportSize({ width: 390, height: 460 });
    const form = setup.getByRole("dialog", { name: "Modellserver" });
    const scroll = form.locator("#panel-body");
    const save = form.getByRole("button", { name: "Speichern" });
    await expect(save).toBeInViewport();
    const before = await save.boundingBox();
    expect(
      await scroll.evaluate((body) => {
        body.scrollTop = body.scrollHeight;
        return body.scrollTop;
      }),
    ).toBeGreaterThan(0);
    expect(await save.boundingBox()).toEqual(before);
    await setup.setViewportSize({ width: 1207, height: 712 });
    await url.fill(endpoint);
    await setup.locator('[name="model"]').fill("fixture");
    await setup.locator('[name="models"]').fill("gpt-5.3-fixture, other");
    await setup.locator('[name="key"]').fill("fixture-token");
    await setup.locator("#apply").click();
    await expect
      .poll(async () => (await api("sidebar")).start.model)
      .toBe("fixture");
    await api("savePersonalProvider", {
      ...(await personalServers())[0],
      key: "own-fixture-key",
    });
    const expired = (await api("createConversation")).createConversation.id;
    const pinned = (await api("createConversation")).createConversation.id;
    await api("setConversationPinned", { id: pinned, pinned: true });
    expect(
      (await api("saveShortChatSettings", { input: { retentionDays: 30 } }))
        .saveShortChatSettings,
    ).toEqual({ retentionDays: 30 });
    await setup.close();
    await stop();
    const old = new DatabaseSync(configured);
    old
      .prepare(
        `UPDATE conversations
      SET created_at='2000-01-01'
      WHERE kind='agent' AND id IN (?,?)`,
      )
      .run(expired, pinned);
    old
      .prepare(
        `INSERT INTO work_queue(kind,id,parent_id,data,created_at)
      VALUES('agent_input','old-input',?,json_object(
        'id','old-input','status','queued','text','Expired work must stay deleted'
      ),'2000-01-01')`,
      )
      .run(expired);
    old.close();
    expect(readFileSync(configured).includes("fixture-token")).toBe(false);
    expect(readFileSync(configured).includes("own-fixture-key")).toBe(false);
    const callsBeforeExpiry = requests.length;
    await start(true);
    await expect
      .poll(async () => (await call("conversation", { id: expired })).status())
      .toBe(400);
    expect(requests).toHaveLength(callsBeforeExpiry);
    expect(
      (await api("conversation", { id: pinned })).conversation.agent.chatPinned,
    ).toBe(true);
    const reopened = new DatabaseSync(configured, { readOnly: true });
    expect(
      reopened
        .prepare("SELECT count(*) AS total FROM work_queue WHERE parent_id=?")
        .get(expired).total,
    ).toBe(0);
    reopened.close();
    const profile = (await api("modelServer")).modelServer;
    expect(profile).toMatchObject({
      url: endpoint,
      hasKey: true,
      model: "fixture",
      models: ["gpt-5.3-fixture", "other"],
    });
    expect(JSON.stringify(profile)).not.toContain("fixture-token");
    const local = (await api("createConversation")).createConversation.id;
    const send = {
      id: "managed-test",
      agentId: local,
      text: "Hello fixture",
      mode: "steer",
    };
    await api("submitInput", send);
    await expect
      .poll(
        async () =>
          (await api("conversation", { id: local })).conversation.messages[0]
            ?.role,
      )
      .toBe("assistant");
    expect(routes.at(-1)).toBe("personal");
    await api("savePersonalProvider", {
      ...(await personalServers())[0],
      remove: true,
    });
    expect((await personalServers())[0].hasKey).toBe(false);
    // Stop with Goose still waiting on the provider. The process must
    // remove its own profile, then recover the same input on restart.
    await api("submitInput", { ...send, id: "shutdown", text: "warten" });
    await expect
      .poll(() => requests.at(-1).messages.at(-1).content)
      .toBe("warten");
    expect(routes.at(-1)).toBe("first");
    expect(profiles()).toHaveLength(1);
    await stop();
    await start(true);
    await expect
      .poll(
        async () =>
          (await api("conversation", { id: local })).conversation.agent.status,
        { timeout: 15000 },
      )
      .toBe("idle");
    const recovered = (await api("conversation", { id: local })).conversation
      .messages;
    expect(
      recovered.filter((m) => m.role === "user" && m.content === "warten"),
    ).toHaveLength(1);
    expect(recovered.filter((m) => m.role === "assistant")).toHaveLength(2);
    const newWorkerChat = async () => {
      const { id } = (await api("createConversation")).createConversation;
      await api("setConversationTarget", { id, target: "machine:vm-fixture" });
      return id;
    };
    const view = async (id) => (await api("conversation", { id })).conversation;
    const clockChat = await newWorkerChat();
    const workersBeforeClock = workerPids();
    const callsBeforeClock = requests.length;
    await api("submitInput", {
      ...send,
      agentId: clockChat,
      id: "clock-for-research",
      text: clockPrompt,
    });
    await expect
      .poll(async () => (await view(clockChat)).messages[0]?.content)
      .toBe("Uhrzeit für die Websuche vorhanden");
    const [clockRequest, clockReply] = requests.slice(callsBeforeClock);
    const { currentTimeUtc } = JSON.parse(clockReply.messages.at(-1).content);
    expect(Date.parse(currentTimeUtc)).toBeGreaterThan(0);
    const clockSystem = clockRequest.messages
      .filter((message) => message.role === "system")
      .map((message) => message.content)
      .join("\n");
    expect(clockSystem.split("\n").at(-1)).toBe(
      `Current time at the start of this turn (UTC): ${currentTimeUtc}.`,
    );
    expect(workerPids()).toEqual(workersBeforeClock);
    const toolReceipts = (id) => {
      const db = new DatabaseSync(configured, { readOnly: true });
      const records = db
        .prepare("SELECT ciphertext FROM credential_records WHERE name LIKE ?")
        .all(`turn/${id}/%`);
      db.close();
      return records;
    };
    const finishedTool = await newWorkerChat();
    await api("submitInput", {
      ...send,
      agentId: finishedTool,
      id: "recover-tool",
      text: "Recover completed tools",
    });
    await expect
      .poll(() => requests.at(-1)?.messages.at(-1).tool_call_id, {
        timeout: 30_000,
      })
      .toBe(`vm-probe-${toolProbeCalls - 1}`);
    expect(toolReceipts(finishedTool)).toHaveLength(toolProbeCalls + 1);
    const workingPage = await context.newPage();
    await workingPage.goto("/#/chats/" + finishedTool);
    await expect(workingPage.locator("#response-status")).toHaveText(
      "Arbeitet …",
    );
    await workingPage.close();
    await stop();
    holdToolReply = false;
    const callsBeforeToolRecovery = requests.length;
    await start(true);
    await expect.poll(() => requests.length).toBe(callsBeforeToolRecovery + 2);
    const restored = requests[callsBeforeToolRecovery].messages;
    expect(restored.filter((message) => message.role === "tool")).toHaveLength(
      toolProbeCalls,
    );
    expect(restored.at(-1)).toMatchObject({
      role: "tool",
      tool_call_id: `vm-probe-${toolProbeCalls - 1}`,
      content: expect.stringContaining("private-tool-output"),
    });
    expect(JSON.parse(requests.at(-1).messages.at(-1).content)).toMatchObject({
      output: `private-tool-output-${toolProbeCalls}`,
      exitCode: 0,
    });
    await expect
      .poll(async () => (await view(finishedTool)).messages[0]?.content)
      .toBe("Restored private-tool-output");
    expect(
      (await view(finishedTool)).messages.filter(
        (message) => message.role === "tool",
      ),
    ).toHaveLength(toolProbeCalls + 1);
    expect(workerPids()).toHaveLength(1);
    await expect.poll(() => workerPids().filter(workerAlive)).toEqual([]);
    expect(toolReceipts(finishedTool)).toEqual([]);

    const interruptedTool = await newWorkerChat();
    await api("submitInput", {
      ...send,
      agentId: interruptedTool,
      id: "interrupted-tool",
      text: "Recover interrupted tool",
    });
    await expect.poll(() => existsSync(uncertainMarker)).toBe(true);
    expect(toolReceipts(interruptedTool)).toHaveLength(2);
    await stop();
    await start(true);
    await expect
      .poll(async () => (await view(interruptedTool)).messages[0]?.content)
      .toContain("before the connection closed");
    expect(workerPids()).toEqual([]);
    expect(readFileSync(uncertainMarker, "utf8")).toBe("started\n");
    expect(toolReceipts(interruptedTool)).toEqual([]);

    const disconnectedTool = await newWorkerChat();
    await api("submitInput", {
      ...send,
      agentId: disconnectedTool,
      id: "disconnected-tool",
      text: "Recover interrupted tool",
    });
    await expect
      .poll(() => readFileSync(uncertainMarker, "utf8"))
      .toBe("started\nstarted\n");
    const liveWorker = workerPids().at(-1);
    expect(workerAlive(liveWorker)).toBe(true);
    process.kill(Number(liveWorker), "SIGKILL");
    await expect
      .poll(async () => (await view(disconnectedTool)).messages[0]?.content)
      .toContain("before the connection closed");
    expect(workerPids()).toEqual([liveWorker]);
    expect(readFileSync(uncertainMarker, "utf8")).toBe("started\nstarted\n");
    expect(toolReceipts(disconnectedTool)).toEqual([]);
    // Two providers serve the same model ID with distinct credentials.
    await api("saveModelServer", {
      create: true,
      url: endpoint.replace("/v1/", "/second/"),
      key: "second-token",
      label: "Second",
      model: "fixture",
      models: [],
    });
    const retrieve = async () =>
      (await api("modelServer")).modelServer.additional[0];
    const otherServer = await retrieve();
    expect(otherServer.name).toBe("Second");
    expect(JSON.stringify(otherServer)).not.toContain("second-token");
    const other = {
      ...model,
      providerId: otherServer.providerId,
      reasoningLevel: "high",
    };
    const catalog = async () => (await api("models", other)).models;
    await api("refreshModels", other);
    expect((await catalog()).map((m) => m.id)).toEqual([
      "discovered",
      "fixture",
    ]);
    expect((await catalog())[0]).toMatchObject({
      contextWindow: 64000,
      inputPrice: 2,
      outputPrice: 4,
    });
    expect((await api("testProvider", other)).testProvider).toBe(true);
    catalogOffline = true;
    expect((await call("refreshModels", other)).ok()).toBe(false);
    expect(await catalog()).toHaveLength(2);
    catalogOffline = false;
    const estimate = {
      contextWindow: 48000,
      pricesKnown: true,
      inputPrice: 2,
      outputPrice: 5,
      cachedPrice: 1,
    };
    expect(
      (
        await call("saveModelMetadata", {
          ...other,
          input: { ...estimate, inputPrice: -1 },
        })
      ).ok(),
    ).toBe(false);
    await api("saveModelMetadata", { ...other, input: estimate });
    await api("refreshModels", other);
    expect((await catalog())[1]).toMatchObject(estimate);
    expect((await call("createConversation", { choice: other })).ok()).toBe(
      false,
    );
    await api("setModelPresetPolicy", {
      revision: 0,
      defaults: { main: other, approver: model },
      presets: [model, other],
    });
    await stop();
    expect(readFileSync(configured).includes("second-token")).toBe(false);
    await start(true);
    expect(await retrieve()).toEqual(otherServer);
    expect((await catalog())[1]).toMatchObject(estimate);
    expect((await api("sidebar")).start.providerId).toBe(other.providerId);
    expect(
      (await api("releasedModels")).choices.map((m) => m.providerName),
    ).toEqual(["Chat Completions", "Second"]);
    const twin = (await api("createConversation")).createConversation.id;
    const secondChat = async () =>
      (await api("conversation", { id: twin })).conversation;
    expect((await secondChat()).conversationModels).toMatchObject({
      main: other,
      approver: model,
    });
    expect(
      (
        await call("setConversationModel", {
          agentId: twin,
          role: "main",
          choice: { ...other, reasoningLevel: "medium" },
        })
      ).ok(),
    ).toBe(false);
    const change = { agentId: local, choice: other, role: "main" };
    expect((await call("setConversationModel", change)).ok()).toBe(false);
    const options = await api("modelOptions", { agentId: local });
    const { confirmDestination } = options.conversationModelPresets.find(
      (m) => m.providerId === other.providerId,
    );
    expect(confirmDestination).toBe(otherServer.destination);
    expect(
      (
        await call("setConversationModel", {
          ...change,
          confirmDestination: profile.destination,
        })
      ).ok(),
    ).toBe(false);
    const modelPage = await context.newPage();
    modelPage.on("pageerror", (e) => errors.push(e.message));
    await modelPage.goto("/#/chats/" + local);
    const modelDraft = modelPage.locator("#draft");
    await expect(modelDraft).toHaveAttribute("data-conversation", local);
    await modelDraft.fill("/model");
    await modelDraft.press("Enter");
    await searchNativePicker(modelPage, "Second");
    await modelPage.keyboard.press("Enter");
    const confirmModel = modelPage.getByRole("button", {
      name: "Anbieter wechseln",
    });
    await expect(confirmModel).toBeVisible();
    await expect(
      modelPage.locator('[name="choice.reasoningLevel"]'),
    ).toHaveCount(0);
    await confirmModel.click();
    await expect
      .poll(
        async () =>
          (await api("conversationModels", { id: local })).conversationModels
            .main.providerId,
      )
      .toBe(other.providerId);
    await modelPage.close();
    await api("setHumanizer", { choice: other });
    const startAt = routes.length;
    await api("submitInput", {
      ...send,
      id: "multi",
      agentId: twin,
      text: "Nutze den Humanizer. Gib mir das Ergebnis als Datei.",
    });
    await expect
      .poll(() => routes.length, { timeout: 15000 })
      .toBe(startAt + 5);
    expect(routes.slice(startAt)).toEqual([
      "second",
      "first",
      "second",
      "second",
      "second",
    ]);
    expect((await secondChat()).messages[0].attachments[0].name).toBe(
      "Brief.txt",
    );
    await api("stopAgent", { agentId: twin });
    const metered = await report();
    expect(
      metered.find(
        (r) => r.providerId === other.providerId && r.purpose === "humanizer",
      ),
    ).toMatchObject({ estimatedCosts: 1, realCost: 0.000044 });
    expect(
      metered.find(
        (r) => r.providerId === "native" && r.purpose === "approver",
      ),
    ).toMatchObject({ unknownPrices: 1 });
    await api("submitInput", { ...send, id: "interrupt", text: "warten" });
    await expect
      .poll(() => requests.at(-1).messages.at(-1).content)
      .toBe("warten");
    expect(routes.at(-1)).toBe("second");
    await api("saveModelServer", { ...otherServer, disconnect: true });
    await expect
      .poll(
        async () =>
          (await api("conversation", { id: local })).conversation.agentInputs[0]
            ?.status,
      )
      .toBe("blocked");
    expect((await call("submitInput", { ...send, id: "offline" })).ok()).toBe(
      false,
    );
    expect((await api("humanizerSettings")).choice).toEqual({});
    expect((await api("releasedModels")).choices).toHaveLength(1);
    await api("setModelPresetPolicy", {
      revision: 1,
      defaults: { main: model },
      presets: [model],
    });
    const originalChat = (await api("createConversation")).createConversation
      .id;
    await api("submitInput", {
      ...send,
      agentId: originalChat,
      id: "original",
    });
    await expect
      .poll(
        async () =>
          (await api("conversation", { id: originalChat })).conversation
            .messages[0]?.role,
      )
      .toBe("assistant");
    expect(routes.at(-1)).toBe("first");
    // The test SDK speaks the production pipe protocol, never the network.
    async function fakeSdk() {
      const fs = await import("node:fs");
      const chunks = [];
      for await (const chunk of process.stdin) chunks.push(chunk);
      const { kind, apiKey, body } = JSON.parse(
        Buffer.concat(chunks).toString(),
      );
      if (
        apiKey !== "sdk-fixture" ||
        kind !== "redpill" ||
        body.stream !== true ||
        process.argv.includes(apiKey) ||
        Object.values(process.env).includes(apiKey)
      )
        throw Error();
      const last = body.messages.at(-1);
      const first = !fs.existsSync(new URL("attempt", import.meta.url));
      fs.writeFileSync(new URL("attempt", import.meta.url), "1");
      const content = first
        ? "Verwerfen"
        : last.role === "tool"
          ? "Bestätigt"
          : "";
      if (content) {
        process.stdout.write(JSON.stringify({ preview: content }) + "\n");
        await new Promise((resolve) => setTimeout(resolve, 750));
      }
      const message = { role: "assistant", content };
      if (last.role !== "tool")
        message.tool_calls = [
          {
            id: "call-verified",
            type: "function",
            function: {
              name: "deliver_file",
              arguments: JSON.stringify({
                name: first ? "Ungeprüft.txt" : "Geprüft.txt",
                content: "Datei",
              }),
            },
          },
        ];
      process.stdout.write(
        JSON.stringify({
          status: first ? 502 : 200,
          result: {
            choices: [
              {
                message,
                finish_reason: message.tool_calls ? "tool_calls" : "stop",
              },
            ],
          },
        }),
      );
    }
    writeFileSync(
      join(work, "worker.mjs"),
      "await (" + fakeSdk.toString() + ")()",
    );
    const sdkServer = {
      create: true,
      label: "Verified",
      model: "fixture",
      models: [],
      key: "sdk-fixture",
      url: "https://api.redpill.ai/v1/chat/completions",
    };
    for (const host of [
      "api.redpill.ai.",
      "API.REDPILL.AI:443",
      "api.redpill.ai/other",
      "attested.lebrel.ai",
    ]) {
      expect(
        (
          await call("saveModelServer", {
            ...sdkServer,
            url: sdkServer.url.replace("api.redpill.ai", host),
          })
        ).ok(),
      ).toBe(false);
    }
    await api("saveModelServer", sdkServer);
    const verified = await retrieve();
    expect(verified.kind).toBe("redpill");
    const selected = { ...model, providerId: verified.providerId };
    await api("setModelPresetPolicy", {
      revision: 2,
      defaults: { main: model },
      presets: [model, selected],
    });
    const sdkId = (await api("createConversation", { choice: selected }))
      .createConversation.id;
    const stateSdk = async () =>
      (await api("conversation", { id: sdkId })).conversation;
    const sdkPage = await context.newPage();
    sdkPage.on("pageerror", (e) => errors.push(e.message));
    sdkPage.on("websocket", (socket) =>
      socket.on("framereceived", ({ payload }) =>
        events.push(JSON.parse(payload)),
      ),
    );
    events.length = 0;
    await sdkPage.goto("/#/chats/" + sdkId);
    await expect
      .poll(
        () =>
          events.some((e) => e.result?.data?.conversation?.agent?.id === sdkId),
        { timeout: 15000 },
      )
      .toBe(true);
    expect((await stateSdk()).conversationModels.main.providerKind).toBe(
      "redpill",
    );
    const liveSdk = () =>
      events
        .filter((e) => e.type === "response")
        .map((e) => JSON.parse(e.data))
        .filter((f) => f.agentId === sdkId);
    await api("submitInput", { ...send, agentId: sdkId, id: "sdk-check" });
    await expect
      .poll(() => liveSdk().some((f) => f.text === "Verwerfen"), {
        timeout: 15000,
      })
      .toBe(true);
    const rejected = liveSdk().find((f) => f.text === "Verwerfen");
    await expect
      .poll(() =>
        liveSdk().some(
          (f) =>
            f.id === rejected.id && f.status === "cancelled" && f.text === "",
        ),
      )
      .toBe(true);
    await expect
      .poll(() =>
        events.some(
          ({ result }) =>
            result?.data?.conversation?.agentRunState?.phase ===
              "retrying_turn" && result.data.conversation.agent.error === "",
        ),
      )
      .toBe(true);
    await expect
      .poll(async () => (await stateSdk()).messages[0]?.content, {
        timeout: 15000,
      })
      .toBe("Bestätigt");
    const resultSdk = await stateSdk();
    expect(
      resultSdk.messages.flatMap((m) => m.attachments ?? []).map((a) => a.name),
    ).toEqual(["Geprüft.txt"]);
    expect(JSON.stringify(resultSdk)).not.toMatch(
      /Verwerfen|Ungeprüft|sdk-fixture/,
    );
    expect(
      liveSdk().some((f) => f.text === "Bestätigt" && f.status === "running"),
    ).toBe(true);
    await sdkPage.close();
    await api("saveModelServer", { ...verified, disconnect: true });
    const moved = { ...profile, url: endpoint.replace("/v1/", "/v2/") };
    expect((await call("saveModelServer", moved)).ok()).toBe(false);
    await api("saveModelServer", { ...moved, removeKey: true });
    expect(
      (
        await call("submitInput", {
          ...send,
          agentId: originalChat,
          id: "no-redirect",
        })
      ).ok(),
    ).toBe(false);
    const active = (await api("modelServer")).modelServer;
    expect(active.hasKey).toBe(false);
    await api("saveModelServer", {
      destination: active.destination,
      disconnect: true,
    });
    expect((await api("sidebar")).start.connected).toBe(false);

    for (const [kind, base, selected] of [
      ["venice", "https://api.venice.ai/api/v1", "e2ee-fixture"],
      ["tinfoil", "https://inference.tinfoil.sh/v1", "fixture"],
      ["chutes", "https://llm.chutes.ai/v1", "fixture-TEE"],
    ]) {
      const url = base + "/chat/completions";
      await api("saveModelServer", {
        create: true,
        label: kind,
        model: selected,
        models: [],
        key: "sdk-fixture",
        url,
      });
      const entry = (await api("modelServer")).modelServer.additional.find(
        (provider) => provider.kind === kind,
      );
      expect(entry).toMatchObject({ kind, url, model: selected });
    }
    const additional = (await api("modelServer")).modelServer.additional;
    const defaults = additional.find((p) => p.kind === "tinfoil");
    const option = additional.find((p) => p.kind === "venice");
    const primaryChoice = {
      providerId: defaults.providerId,
      modelId: defaults.model,
    };
    const alternateChoice = {
      providerId: option.providerId,
      modelId: option.model,
    };
    const release = (await api("modelPresetPolicy")).modelPresetPolicy;
    await api("setModelPresetPolicy", {
      revision: release.revision,
      defaults: { main: primaryChoice },
      presets: [primaryChoice, alternateChoice],
    });
    await api("savePrivateChatSettings", { choice: primaryChoice });
    const placement = await api("privateTargets");
    expect(placement.choice).toEqual(primaryChoice);
    expect(placement.choices).toEqual(
      expect.arrayContaining([expect.objectContaining(alternateChoice)]),
    );
    const inspect = await context.newPage();
    await inspect.goto("/");
    const privateChoice = (choice) =>
      inspect.evaluate(
        (choice) =>
          new Promise((resolve, reject) => {
            const s = new WebSocket("/private-chat?network=vpn&choice=1");
            const timer = setTimeout(() => {
              s.close();
              reject(new Error("No close from private session"));
            }, 10000);
            s.onopen = () => s.send(JSON.stringify({ type: "model", choice }));
            s.onclose = ({ reason }) => {
              clearTimeout(timer);
              resolve(reason);
            };
          }),
        choice,
      );
    expect(["vpn", "swap"]).toContain(await privateChoice(alternateChoice));
    expect(
      await privateChoice({ ...alternateChoice, modelId: "unreleased" }),
    ).toBe("model");
    await api("savePrivateChatSettings", { choice: {} });
    expect(await privateChoice(alternateChoice)).toBe("model");
    await inspect.close();

    const account = (
      await api("saveUser", {
        input: {
          username: "provider-owner",
          name: "Provider owner",
          role: "user",
          monthlyTokenLimit: 0,
          monthlyCostLimit: 0,
        },
        password,
      })
    ).saveUser;
    await api("setTargetGrants", {
      id: account.id,
      targets: ["machine:vm-fixture"],
    });
    const ownerContext = await browser.newContext({ baseURL });
    const ownerCall = (query, variables = {}) =>
      ownerContext.request.post("/api", {
        data: { query, variables },
        headers: { Origin: baseURL, Connection: "close" },
      });
    const ownerApi = async (...args) => {
      const result = await ownerCall(...args);
      const data = await result.json();
      if (!result.ok()) throw new Error(args[0] + " " + data.message);
      return data;
    };
    await ownerApi("login", { username: "provider-owner", password });
    const draftProvider = {
      personal: true,
      create: true,
      model: "owner-model",
      models: [],
      key: "owner-secret-fixture",
    };
    expect(
      (
        await ownerCall("saveModelServer", { ...draftProvider, url: endpoint })
      ).ok(),
    ).toBe(false);
    const ownerPage = await ownerContext.newPage();
    ownerPage.on("pageerror", (e) => errors.push(e.message));
    await openHome(ownerPage);
    const settingsDraft = ownerPage.locator("#draft");
    const identityEmail = ownerPage.locator('#panel [name="identity.email"]');
    await settingsDraft.fill("Entwurf vor den Einstellungen");
    await ownerPage.goto("/#/settings/personal/connections/git-identity");
    await expect(identityEmail).toHaveCount(1);
    await nativeForm(ownerPage);
    await ownerPage.goBack();
    await expect(settingsDraft).toBeVisible();
    await expect(settingsDraft).toHaveValue("Entwurf vor den Einstellungen");
    await ownerPage.goForward();
    await expect(identityEmail).toHaveCount(1);
    await nativeForm(ownerPage);
    await ownerPage.reload();
    await expect(identityEmail).toHaveCount(1);
    await nativeForm(ownerPage);
    await ownerPage.goBack();
    await expect(settingsDraft).toBeVisible();
    await settingsDraft.fill("");
    await chooseCommand(ownerPage, "Meine Anbieter");
    await ownerPage
      .getByRole("button", { name: "Anbieter hinzufügen" })
      .click();
    await ownerPage
      .getByRole("button", { name: "Erweiterte Einstellungen" })
      .click();
    await ownerPage
      .locator('select[name="url"]')
      .selectOption({ label: "RedPill" });
    await ownerPage.locator('[name="model"]').fill(draftProvider.model);
    await ownerPage.locator('[name="key"]').fill(draftProvider.key);
    await ownerPage.locator("#apply").click();
    await expect(
      ownerPage.getByRole("heading", { name: "Eigene Verbindungen" }),
    ).toBeVisible();
    const [owned] = (await ownerApi("modelServer", { personal: true }))
      .modelServer.additional;
    expect(owned).toMatchObject({
      kind: "redpill",
      personal: true,
      model: draftProvider.model,
      hasKey: true,
    });
    const ownChoice = { providerId: owned.providerId, modelId: owned.model };
    expect(JSON.stringify(await ownerApi("personalProviders"))).not.toContain(
      draftProvider.key,
    );
    expect(
      (await api("modelServer")).modelServer.additional,
    ).not.toContainEqual(
      expect.objectContaining({ providerId: owned.providerId }),
    );
    expect((await api("releasedModels")).choices).not.toContainEqual(
      expect.objectContaining(ownChoice),
    );
    for (const q of [
      "models",
      "refreshModels",
      "testProvider",
      "saveModelMetadata",
    ]) {
      expect((await call(q, ownChoice)).ok()).toBe(false);
    }
    expect((await call("createConversation", { choice: ownChoice })).ok()).toBe(
      false,
    );
    expect(
      (
        await call("saveModelServer", {
          ...owned,
          personal: true,
          disconnect: true,
        })
      ).ok(),
    ).toBe(false);
    expect((await ownerApi("releasedModels")).choices).toContainEqual(
      expect.objectContaining({ ...ownChoice, personal: true }),
    );
    expect((await ownerApi("models", ownChoice)).models).toContainEqual(
      expect.objectContaining({ id: ownChoice.modelId }),
    );
    await ownerApi("saveModelMetadata", {
      ...ownChoice,
      input: {
        contextWindow: 16384,
        pricesKnown: true,
        inputPrice: 1,
        outputPrice: 2,
      },
    });
    await ownerApi("setPersonalModelDefaults", {
      defaults: { main: ownChoice, approver: ownChoice },
    });
    expect((await ownerApi("sidebar")).start).toMatchObject({
      providerId: owned.providerId,
      model: owned.model,
    });
    await api("setTargetGrants", { id: account.id, targets: [] });
    await api("saveWebSettings", {
      provider: "tinfoil",
      key: "search-fixture",
    });
    writeFileSync(
      join(work, "worker.mjs"),
      `
      import { appendFileSync, existsSync } from "node:fs";
      const parts = [];
      for await (const part of process.stdin) parts.push(part);
      const {kind, apiKey, body} = JSON.parse(Buffer.concat(parts));
      const send = result => process.stdout.write(JSON.stringify({status:200,result}));
      if (kind === "tinfoil-web" && apiKey === "search-fixture" && body.name === "search") {
        if (body.arguments.query === "Nicht erreichbar") {
          appendFileSync(new URL("search-failures", import.meta.url), "1");
          process.stdout.write(JSON.stringify({status:503}));
        } else {
          send({results:[{title:"Search fixture", url:"https://example.test/", content:"Websuche aus dem Fixture"}]});
        }
      } else {
        if (kind !== "redpill" || apiKey !== "owner-secret-fixture" || body.model !== "owner-model") throw Error();
        const last = body.messages.at(-1);
        const prompt = Array.isArray(last.content) ? last.content[0]?.text : last.content;
        const message = {role:"assistant", content:prompt + ", eigene Verbindung"};
        if (prompt === "DSML testen") {
          message.content = [
            "Ich führe den Test aus.",
            "<｜DSML｜ calls>",
            '<｜DSML｜ invoke name="run_shell">',
            '<｜DSML｜ parameter name="command" string="true">printf vm</｜DSML｜ parameter>',
            "</｜DSML｜ invoke>",
            "</｜DSML｜ calls>",
            "Danach prüfe ich das Ergebnis.",
          ].join("\\n");
        }
        if (prompt === "Fehlerhaften Aufruf wiederholen") {
          const first = new URL("tool-retry", import.meta.url);
          if (!existsSync(first)) {
            appendFileSync(first, "1");
            send({choices:[{message:{...message,content:"",tool_calls:[]},finish_reason:"tool_calls"}]});
            process.exit(0);
          }
        }
        const hasShell = body.tools?.some(tool => tool.function.name === "run_shell");
        if (prompt === "Test" || prompt === "Bild prüfen") {
          const parts = last.content;
          if (!hasShell || parts.length !== 2 || parts.some(p => p.type !== "text")) throw Error();
          const ref = JSON.parse(parts[1].text);
          const file = prompt === "Test" ? "Start.txt" : "Beispiel.png";
          if (ref.vm_path !== "$ZENTRALE_INPUTS/1/" + file || "content" in ref) throw Error();
        }
        if (prompt === "Bild erneut prüfen") {
          const old = body.messages.find(m => m.role === "user" && m.content === "Bild prüfen");
          if (!old || /image_url|file_data|ZENTRALE_INPUTS/.test(JSON.stringify(body.messages))) throw Error();
          message.content = "Keine alten Bilddaten";
        }
        if (last.content === "Websuche testen" && hasShell) throw Error("A chat without a VM must not offer a shell");
        if (last.content.startsWith?.("Webseite testen") &&
            (hasShell || !body.tools.some(tool => tool.function.name === "web_fetch"))) throw Error("Expected a VM-free web reader");
        if (last.content === "Führe den Testbefehl aus" && !hasShell) {
          message.content = "Wähle eine Maschine oder einen Pool für die MicroVM.";
        }
        const tool = prompt === "Bild prüfen"
          ? ["run_shell", {command:'wc -c < "$ZENTRALE_INPUTS/1/Beispiel.png"'}]
          : last.content === "Websuche testen" ? ["web_search",{query:"Test"}]
          : last.content === "Fehlschlagende Websuche testen" ? ["web_search",{query:"Nicht erreichbar"}]
          : last.content === "Webseite testen, intern" ? ["web_fetch",{url:"http://127.0.0.1/"}]
          : last.content === "Webseite testen, öffentlich" ? ["web_fetch",{url:"https://example.com/?fixture=example"}]
          : last.content === "Führe den Testbefehl aus" && hasShell ? ["run_shell",{command:"printf vm"}]
          : last.content === "Ungültige Pfade testen" ? ["deliver_file",{name:"fixture.pdf",path:"/outside.pdf"}] : null;
        if (last.role === "tool") {
          const output = JSON.parse(last.content);
          if (last.tool_call_id === "second-search") {
            const [call, first] = body.messages.slice(-3);
            if (call.tool_calls?.map(tool => tool.id).join(",") !== "first-search,second-search" ||
                first.tool_call_id !== "first-search" || !output.error) throw Error();
            message.content = JSON.parse(first.content).results[0].snippet + ", " + output.error;
          } else {
            message.content = output.error ?? (last.tool_call_id === "web_fetch"
              ? output.title + ": " + (output.content.includes("documentation examples") ? "Webseitentext verfügbar" : "Webseitentext fehlt")
              : last.tool_call_id === "web_search"
              ? output.results[0].snippet
              : "Befehl abgeschlossen: " + output.exitCode);
          }
        }
        if (last.role === "tool" && body.messages.at(-2).tool_calls?.[0]?.function.arguments.includes("Beispiel.png")) {
          message.content = "Bildgröße in der VM: " + JSON.parse(last.content).output.trim();
        }
        const calls = last.content === "Zwei Websuchen testen"
          ? [["first-search", "web_search", {query:"Test"}], ["second-search", "web_search", {query:"Nicht erreichbar"}]]
          : tool ? [[tool[0], ...tool]] : [];
        if (calls.length) {
          message.tool_calls = calls.map(([id, name, args]) => ({id,type:"function",function:{name,arguments:JSON.stringify(args)}}));
        }
        send({choices:[{message,finish_reason:calls.length?"tool_calls":"stop"}],usage:{prompt_tokens:2,completion_tokens:3}});
      }
    `,
    );
    await ownerPage.close();
    await stop();
    expect(readFileSync(configured).includes(draftProvider.key)).toBe(false);
    await start(true, true);
    expect((await ownerApi("sidebar")).start).toMatchObject({
      providerId: owned.providerId,
      model: owned.model,
    });
    const conversationPage = await ownerContext.newPage();
    conversationPage.on("pageerror", (e) => errors.push(e.message));
    await openHome(conversationPage);
    const ownerDraft = conversationPage.locator("#draft");
    await expect(ownerDraft).toBeVisible();
    await ownerDraft.fill("/thinking");
    await ownerDraft.press("Enter");
    await searchNativePicker(conversationPage, "low");
    await conversationPage.keyboard.press("Enter");
    await expect(
      conversationPage.locator('#panel input[role="combobox"]'),
    ).toHaveCount(0);
    const ownerDirectory = async () =>
      (await ownerApi("conversationDirectory")).conversationDirectory
        .map((chat) => chat.id)
        .sort();
    const beforeDraft = await ownerDirectory();
    const attach = conversationPage.getByRole("button", {
      name: "Dateien anhängen",
    });
    const picker = conversationPage.waitForEvent("filechooser");
    await attach.click();
    await (
      await picker
    ).setFiles({
      name: "Start.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("Anhang von der Startseite"),
    });
    await expect(conversationPage).toHaveURL(/#\/chats$/);
    expect(await ownerDirectory()).toEqual(beforeDraft);
    let uploadAttempts = 0;
    await conversationPage.route("**/attachments/**", async (route) => {
      if (route.request().method() === "POST" && ++uploadAttempts === 1) {
        await route.abort();
      } else {
        await route.continue();
      }
    });
    await ownerDraft.fill("Test");
    const composer = await ownerDraft.boundingBox();
    await conversationPage.mouse.click(
      composer.x + composer.width - 24,
      composer.y + composer.height + 23,
    );
    await expect(conversationPage).toHaveURL(/#\/chats\/[a-z0-9]+$/);
    const ownerChat = conversationPage.url().split("/").at(-1);
    await expect.poll(() => uploadAttempts).toBe(1);
    await expect(attach).toBeVisible();
    await expect(ownerDraft).toHaveValue("Test");
    await ownerDraft.press("Enter");
    const snapshot = async () =>
      (await ownerApi("conversation", { id: ownerChat })).conversation;
    const prompt = (id, text) =>
      ownerApi("submitInput", { ...send, agentId: ownerChat, id, text });
    const answer = async (text) =>
      expect
        .poll(async () => (await snapshot()).messages[0]?.content)
        .toBe(text);
    await expect
      .poll(async () => (await snapshot()).agent.error)
      .toContain("Für Anhänge brauchst du eine MicroVM");
    expect((await snapshot()).agentInputs).toMatchObject([
      { status: "blocked", attachments: [{ name: "Start.txt" }] },
    ]);
    await api("setTargetGrants", {
      id: account.id,
      targets: ["machine:vm-fixture"],
    });
    await ownerApi("setConversationTarget", {
      id: ownerChat,
      target: "machine:vm-fixture",
    });
    await ownerApi("resumeInputs", { agentId: ownerChat });
    await answer("Test, eigene Verbindung");
    await ownerApi("setConversationTarget", { id: ownerChat, target: "" });
    await api("setTargetGrants", { id: account.id, targets: [] });
    expect(
      (await ownerApi("conversationModels", { id: ownerChat }))
        .conversationModels.main.reasoningLevel,
    ).toBe("low");
    expect(uploadAttempts).toBe(2);
    expect(await ownerDirectory()).toEqual([...beforeDraft, ownerChat].sort());
    expect(
      (await snapshot()).messages.find((message) => message.role === "user")
        ?.attachments,
    ).toMatchObject([{ name: "Start.txt" }]);
    expect(workerPids()).toEqual([]);
    expect((await ownerApi("agentWorkspaces")).agentWorkspaces).toEqual([]);

    await prompt("web", "Websuche testen");
    await answer("Websuche aus dem Fixture");
    await prompt("web-offline", "Fehlschlagende Websuche testen");
    await answer("Web search is unavailable.");
    expect(readFileSync(join(work, "search-failures"), "utf8")).toBe("1");
    await prompt("web-two", "Zwei Websuchen testen");
    await answer("Websuche aus dem Fixture, Web search is unavailable.");
    expect(readFileSync(join(work, "search-failures"), "utf8")).toBe("11");
    expect(workerPids()).toEqual([]);

    await prompt("fetch-internal", "Webseite testen, intern");
    await answer(
      "Webseitenabruf ist nur für öffentliche HTTP- und HTTPS-Adressen möglich.",
    );
    if (process.env.ZENTRALE_WEB_FETCH_LIVE === "1") {
      await prompt("fetch-public", "Webseite testen, öffentlich");
      await answer("Example Domain: Webseitentext verfügbar");
      const fetchActivity = (await snapshot()).messages
        .flatMap((message) => message.activities ?? [])
        .find((entry) => entry.name === "web_fetch" && entry.success);
      expect(fetchActivity.content).toMatchObject({
        title: "Example Domain",
        url: "https://example.com/",
      });
      expect(fetchActivity.arguments).not.toContain("fixture=");
      expect(fetchActivity.content).not.toHaveProperty("content");
    }
    expect(workerPids()).toEqual([]);

    await prompt("invalid-tool-args", "Ungültige Pfade testen");
    await expect
      .poll(async () => (await snapshot()).messages[0]?.content)
      .toContain("relative to the chat workspace");
    expect(workerPids()).toEqual([]);

    await prompt("retry-empty-tool", "Fehlerhaften Aufruf wiederholen");
    await expect(conversationPage.locator("#response-status")).toContainText(
      "Versuch 2 von 3",
    );
    const retry = await snapshot();
    expect(retry.agentRunState.phase).toBe("retrying_turn");
    expect(retry.agentRunState.retry).toMatchObject({
      attempt: 2,
      maxAttempts: 3,
      delaySeconds: 4,
      reason: expect.stringContaining("Werkzeugschritt"),
    });
    expect(retry.agent.error).toBe("");
    await answer("Fehlerhaften Aufruf wiederholen, eigene Verbindung");

    await prompt("vm", "Führe den Testbefehl aus");
    await expect
      .poll(async () => (await snapshot()).messages[0]?.content)
      .toContain("Maschine oder einen Pool");
    expect((await snapshot()).agent.status).toBe("idle");
    expect(
      (await snapshot()).messages.flatMap((m) => m.activities ?? []),
    ).not.toContainEqual(expect.objectContaining({ name: "run_shell" }));
    expect(workerPids()).toEqual([]);
    expect((await ownerApi("agentWorkspaces")).agentWorkspaces).toEqual([]);

    await api("setTargetGrants", {
      id: account.id,
      targets: ["machine:vm-fixture"],
    });
    await ownerApi("setConversationTarget", {
      id: ownerChat,
      target: "machine:vm-fixture",
    });
    const picture = Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jA1kAAAAASUVORK5CYII=",
      "base64",
    );
    const uploadPicture = await ownerContext.request.post(
      `/attachments/${ownerChat}/picture?name=Beispiel.png`,
      { data: picture, headers: { Origin: baseURL } },
    );
    expect(uploadPicture.ok()).toBe(true);
    await ownerApi("submitInput", {
      ...send,
      agentId: ownerChat,
      id: "picture-first",
      text: "Bild prüfen",
      attachmentIds: ["picture"],
    });
    await answer("Bildgröße in der VM: " + picture.length);
    await prompt("picture-follow-up", "Bild erneut prüfen");
    await expect
      .poll(async () => {
        const current = await snapshot();
        return current.agent.status === "idle" &&
          current.messages[1]?.content === "Bild erneut prüfen"
          ? current.messages[0]?.content
          : null;
      })
      .toBe("Keine alten Bilddaten");

    await prompt("vm-selected", "Führe den Testbefehl aus");
    await answer("Befehl abgeschlossen: 0");
    expect(workerPids()).not.toEqual([]);
    expect((await ownerApi("agentWorkspaces")).agentWorkspaces.length).toBe(1);
    await prompt("dsml", "DSML testen");
    await answer("Befehl abgeschlossen: 0");
    const afterDsml = (await snapshot()).messages;
    expect(afterDsml.slice(0, 3).map((m) => m.role)).toEqual([
      "assistant",
      "tool",
      "user",
    ]);
    expect(afterDsml[1].activities[0].name).toBe("run_shell");
    expect(afterDsml.map((m) => m.content).join("")).not.toContain("DSML｜");

    await chooseCommand(conversationPage, "Neue Unterhaltung");
    await expect(conversationPage).toHaveURL(/#\/chats$/);
    await expect(ownerDraft).toBeVisible();
    await expect(ownerDraft).not.toHaveAttribute(
      "data-conversation",
      ownerChat,
    );
    const chatsBeforePlacement = await ownerDirectory();
    const workersBeforePlacement = workerPids();
    await ownerDraft.fill("/machine");
    await expect(conversationPage.locator("#command-selection")).toHaveText(
      /^\/machine, /,
    );
    await ownerDraft.press("Enter");
    await nativeForm(conversationPage);
    await expect(
      conversationPage
        .locator('#panel [role="option"]')
        .filter({ hasText: "Automatisch" }),
    ).toHaveCount(1);
    await searchNativePicker(conversationPage, "VM worker fixture");
    await conversationPage.keyboard.press("Enter");
    await expect(
      conversationPage.locator('#panel input[role="combobox"]'),
    ).toHaveCount(0);
    await expect(conversationPage).toHaveURL(/#\/chats$/);
    expect(await ownerDirectory()).toEqual(chatsBeforePlacement);
    expect(workerPids()).toEqual(workersBeforePlacement);

    const creation = conversationPage.waitForRequest(
      (request) =>
        request.url().endsWith("/api") &&
        request.postDataJSON()?.query === "createConversation",
    );
    await ownerDraft.fill("Test mit vorausgewählter Maschine");
    await ownerDraft.press("Enter");
    expect((await creation).postDataJSON().variables.target).toBe(
      "machine:vm-fixture",
    );
    await expect(conversationPage).toHaveURL(/#\/chats\/[a-z0-9]+$/);
    const newChat = conversationPage.url().split("/").at(-1);
    expect(
      (await ownerApi("placement", { id: newChat })).agent.preferredTarget,
    ).toBe("machine:vm-fixture");
    await expect
      .poll(
        async () =>
          (await ownerApi("conversation", { id: newChat })).conversation
            .messages[0]?.content,
      )
      .toBe("Test mit vorausgewählter Maschine, eigene Verbindung");
    expect(workerPids()).toEqual(workersBeforePlacement);

    await conversationPage.goto("/#/settings/personal/models/providers");
    await expect(conversationPage.locator("#panel")).toHaveAttribute(
      "data-native-body",
      "",
    );
    const disconnect = conversationPage.locator(
      '#panel button[data-gpui-icon][aria-label^="Verbindung trennen, "]',
    );
    await expect(disconnect).toHaveAttribute(
      "aria-label",
      `Verbindung trennen, ${owned.name}`,
    );
    await disconnect.evaluate((button) => button.click());
    await conversationPage
      .locator("#dismiss")
      .evaluate((button) => button.click());
    await expect(disconnect).toHaveCount(1);
    await disconnect.evaluate((button) => button.click());
    await conversationPage
      .locator("#apply")
      .evaluate((button) => button.click());
    await expect(disconnect).toHaveCount(0);
    expect(
      (await ownerApi("conversation", { id: ownerChat })).conversation.messages
        .length,
    ).toBeGreaterThan(0);
    expect((await ownerApi("releasedModels")).choices).not.toContainEqual(
      expect.objectContaining(ownChoice),
    );
    expect(
      (
        await ownerCall("submitInput", {
          ...send,
          agentId: ownerChat,
          id: "revoked-provider",
        })
      ).ok(),
    ).toBe(false);
    await ownerContext.close();
  }
  expect(errors).toEqual([]);
  console.log(
    "native migration, GPUI, Goose, MCP, sessions, streaming, retry, steering, restart and access checks passed",
  );
} finally {
  await browser?.close();
  await stop();
  provider.closeAllConnections();
  provider.close();
  rmSync(work, { recursive: true, force: true });
}
