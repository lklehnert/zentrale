import { openVMTerminal } from "./fixtures/chat-actions";
import { expect, test, type Page, type WebSocketRoute } from "@playwright/test";
import { installPushFixture } from "./fixtures/push-fixture";
import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";
import {
  agent,
  agents,
  config,
  project,
  transcript,
} from "./fixtures/visual-data";
import type { Goal, Message } from "../src/generated";
import { pythonHereDoc } from "./fixtures/embedded-source";

function message(
  id: string,
  role: string,
  content: string,
  minute: number,
): Message {
  return {
    ...transcript.messages[0],
    id,
    lineageId: id,
    role,
    content,
    wire: "",
    callId: "",
    toolCommand: null,
    toolName: "",
    change: null,
    changes: [],
    activities: [],
    attachments: [],
    createdAt: new Date(Date.UTC(2026, 0, 1, 0, minute)).toISOString(),
  };
}
const completed: Goal = {
  id: "old-goal",
  agentId: agent.id,
  objective: "Ein fest verankertes abgeschlossenes Ziel",
  origin: "agent",
  status: "complete",
  requestedStatus: "",
  requestReason: "",
  requestedBlocker: "",
  sourceInputIds: [],
  revision: 2,
  continuations: 0,
  blockedAttempts: 0,
  blocker: "",
  reason: "Fertig",
  evidence: "Geprüft",
  createdAt: "2026-01-01T00:00:00Z",
  updatedAt: "2026-01-01T00:02:00Z",
};

async function fixture(
  page: Page,
  messages: Message[],
  goals: Goal[] = [],
  olderDelay = 0,
) {
  let socket: WebSocketRoute | undefined;
  const cursors: string[] = [];
  const resolve = async (
    query: string,
    variables: Record<string, any> = {},
  ) => {
    let data: unknown = config;
    if (query.includes("status{"))
      data = {
        status: {
          authenticated: true,
          needsSetup: false,
          githubConnected: false,
        },
      };
    else if (isTranscriptQuery(query)) {
      const history = [
        ...messages,
        ...goals.map((goal) => ({
          ...message(`goal:${goal.id}`, "goal", JSON.stringify(goal), 0),
          createdAt: goal.updatedAt,
        })),
      ];
      if (goals.length)
        history.sort(
          (left, right) =>
            left.createdAt.localeCompare(right.createdAt) ||
            left.id.localeCompare(right.id),
        );
      if (variables.beforeId) {
        if (olderDelay)
          await new Promise((resolve) => setTimeout(resolve, olderDelay));
        const before = history.findIndex(
          (item) => item.id === variables.beforeId,
        );
        data = {
          messages: history.slice(Math.max(0, before - 100), before).reverse(),
        };
      } else
        data = {
          ...transcript,
          agent: { ...agent, status: "idle" },
          messages: history.slice(-100).reverse(),
          recentMessages: [],
          goal: goals.at(-1) ?? null,
          questions: [],
          jobs: [],
        };
    } else if (query.includes("agents:conversations(workspaceId:"))
      data = { project, agents };
    return bootstrapData(query, data);
  };
  const push = await installPushFixture(page, resolve, (connection) => {
    socket = connection;
  });
  await page.route("**/graphql", async (route) => {
    const { query, variables = {} } = route.request().postDataJSON();
    if (isTranscriptQuery(query) && variables.beforeId)
      cursors.push(variables.beforeId);
    await route.fulfill({ json: { data: await resolve(query, variables) } });
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  return {
    cursors,
    refresh: async () => {
      await expect.poll(() => Boolean(socket)).toBe(true);
      await push.push();
    },
  };
}

test("agent replies render TeX without interpreting code or prices", async ({
  page,
}) => {
  const interval = String.raw`0{,}590040 \le p_c \le 0{,}59750453125`;
  const reply = [
    String.raw`Die Grenzen sind \(${interval}\), mit einem \(2\times2\)-Rechteck.`,
    "Die Rechnung $x_1+x_2$ kostet zwischen $5 und $10.",
    "",
    String.raw`\[`,
    String.raw`\frac{1}{2}`,
    String.raw`\]`,
    "",
    "$$",
    String.raw`\sum_{i=1}^{n} x_i`,
    "$$",
    "",
    "TeX als Code `" + String.raw`\(x_0\)` + "`.",
    "",
    "```tex",
    "$$x^2$$",
    "```",
    "",
    String.raw`Ungültiger Befehl \(\frac\).`,
  ].join("\n");
  await fixture(page, [message("math", "assistant", reply, 1)]);

  await expect(page.locator(".katex")).toHaveCount(5);
  await expect(page.locator(".katex-display")).toHaveCount(2);
  await expect(page.locator(".katex-mathml annotation").first()).toHaveText(
    interval,
  );
  await expect(
    page.getByText("kostet zwischen $5 und $10.", { exact: false }),
  ).toBeVisible();
  await expect(page.locator("p code")).toHaveText(String.raw`\(x_0\)`);
  await expect(page.locator("pre code")).toHaveText("$$x^2$$");
  await expect(
    page.getByText(String.raw`\(\frac\)`, { exact: true }),
  ).toBeVisible();
});

test("structured Markdown stays local and footnotes keep the current chat", async ({
  page,
}) => {
  const reply = [
    "Siehe https://example.test/bericht und [Details](javascript:alert(1)).",
    "",
    "- [x] geprüft",
    "- [ ] offen",
    "",
    "| Name | Ergebnis |",
    "|---|---|",
    "| Versuch | ~~alt~~ |",
    "",
    "Handbuch[^7]",
    "",
    "[^7]: Verweis",
    "",
    '<img src="https://example.test/external">',
  ].join("\n");
  const remote: string[] = [];
  page.on("request", (r) => {
    if (r.url().includes("example.test")) remote.push(r.url());
  });
  await fixture(page, [message("structure", "assistant", reply, 1)]);
  await expect(
    page.getByRole("link", { name: "https://example.test/bericht" }),
  ).toHaveAttribute("href", "https://example.test/bericht");
  await expect(
    page.getByRole("link", { name: "Details", exact: true }),
  ).toHaveCount(0);
  await expect(page.locator("li input[disabled][type=checkbox]")).toHaveCount(
    2,
  );
  await expect(
    page.locator("table th").filter({ hasText: "Ergebnis" }),
  ).toBeVisible();
  await expect(page.locator("table td del")).toHaveText("alt");
  const before = page.url();
  await page.locator("sup button").click();
  expect(page.url()).toBe(before);
  await expect(
    page.locator("aside").filter({ hasText: "Verweis" }),
  ).toBeVisible();
  expect(remote).toEqual([]);
});

test("missing terminal and highlighter chunks leave the conversation usable", async ({
  page,
}) => {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await page.route(
    /\/assets\/(syntax-highlight|vm-terminal)-[^/]+\.js$/,
    (route) => route.fulfill({ status: 404 }),
  );
  await fixture(page, [
    message("code", "assistant", "Ausgabe:\n\n```python\nprint(42)\n```", 1),
  ]);
  await expect(
    page.getByText("Ein Teil der Anwendung konnte nicht geladen werden."),
  ).toBeVisible();
  await expect(page.locator("pre").getByText("print(42)")).toBeVisible();
  await expect(page.locator(".syntax-highlight")).toHaveCount(0);
  await page
    .getByRole("button", { name: "Benachrichtigung schließen", exact: true })
    .click();
  await openVMTerminal(page);
  const unavailable = page.getByRole("alert").filter({
    hasText: "Terminal konnte nicht geladen werden.",
  });
  await expect(
    unavailable.getByRole("button", { name: "Seite neu laden" }),
  ).toBeVisible();
  await unavailable
    .getByRole("button", { name: "Schließen", exact: true })
    .click();
  await expect(unavailable).toHaveCount(0);
  await expect(page.locator("pre").getByText("print(42)")).toBeVisible();
  expect(errors).toEqual([]);
});

test("completed goals stay between their historical messages after new output and reload", async ({
  page,
}) => {
  const messages = [
    message("before", "assistant", "Arbeit vor dem Abschluss", 1),
    message("after", "user", "Neue Arbeit nach dem Abschluss", 3),
  ];
  const state = await fixture(page, messages, [completed]);
  const goalShortcut = page.locator("[data-chat-header]").getByRole("button", {
    name: "Zielstatus · Kein Codex-Ziel",
  });
  await expect(goalShortcut).toBeVisible();
  await goalShortcut.click();
  const recap = page.getByRole("dialog");
  await expect(recap.getByRole("region", { name: "Zielstatus" })).toContainText(
    "Gespeichertes Arbeitsziel",
  );
  await recap.getByRole("button", { name: "Schließen", exact: true }).click();
  const timeline = page.getByRole("list", {
    name: "Nachrichten und Werkzeugaktivität",
  });
  await expect(
    timeline.getByRole("region", { name: "Zielstatus" }),
  ).toHaveCount(1);
  await expect(timeline.getByRole("region", { name: "Zielstatus" })).toHaveCSS(
    "padding",
    "4px",
  );
  const order = () =>
    timeline
      .locator("[data-message-id], [data-goal-id]")
      .evaluateAll((items) =>
        items.map(
          (item) =>
            item.getAttribute("data-message-id") ??
            item.getAttribute("data-goal-id"),
        ),
      );
  await expect.poll(order).toEqual(["before", "old-goal", "after"]);
  messages.push(message("later", "assistant", "Noch eine spätere Antwort", 4));
  await state.refresh();
  await expect.poll(order).toEqual(["before", "old-goal", "after", "later"]);
  await page.reload();
  await expect.poll(order).toEqual(["before", "old-goal", "after", "later"]);
  await timeline.getByRole("button", { name: /Arbeitsziel/ }).click();
  await expect(timeline.getByRole("region", { name: "Zielstatus" })).toHaveCSS(
    "padding",
    "4px",
  );
  expect(
    (await timeline.getByRole("button", { name: /Arbeitsziel/ }).boundingBox())!
      .height,
  ).toBeGreaterThanOrEqual(44);
  await expect(
    page.getByText(
      "Vom Agenten formuliert. Die ursprünglichen Nutzeranweisungen gelten weiterhin.",
    ),
  ).toHaveCount(0);
});

test("old completed goals are absent until their ordinary scrollback page arrives", async ({
  page,
}) => {
  const messages = Array.from({ length: 105 }, (_, index) =>
    message(
      `history-${index}`,
      "assistant",
      `History row ${index}\n\n` + "Content. ".repeat(30),
      index + 10,
    ),
  );
  const goals = Array.from({ length: 8 }, (_, index) => ({
    ...completed,
    id: `archived-${index}`,
    objective: `Archived objective ${index}`,
    updatedAt: new Date(Date.UTC(2026, 0, 1, 0, index + 1)).toISOString(),
  }));
  const state = await fixture(page, messages, goals, 1500);
  await expect(page.getByText(/History row 104/)).toBeVisible();
  await expect(page.locator("[data-goal-id]")).toHaveCount(0);
  await page.evaluate(() => scrollTo(0, 0));
  await expect.poll(() => state.cursors.length).toBe(1);
  // In-flight scrollback must not eagerly inject the full goal catalog.
  await expect(page.locator("[data-goal-id]")).toHaveCount(0);
  await expect
    .poll(() => page.locator("[data-transcript-item]").count())
    .toBe(113);
  await page.evaluate(() => scrollTo(0, 0));
  await expect(
    page.getByRole("button", { name: /Arbeitsziel Archived objective 0/ }),
  ).toBeVisible();
});

test("failed command output stays inside its disclosure and is not duplicated", async ({
  page,
}) => {
  const call = message("command-call", "assistant", "", 1);
  call.wire = JSON.stringify([
    {
      type: "function_call",
      call_id: "cmd-1",
      name: "exec_command",
      arguments: JSON.stringify({ cmd: "make test" }),
    },
  ]);
  const result = message(
    "command-result",
    "tool",
    JSON.stringify({
      error: "Process exited with status 1\nunique command stderr",
      result: {
        job: {
          status: "failed",
          output: "unique command stderr",
          error: "Process exited with status 1\nunique command stderr",
        },
      },
    }),
    2,
  );
  result.callId = "cmd-1";
  result.toolName = "exec_command";
  await fixture(page, [call, result]);
  const disclosure = page.getByRole("button", {
    name: /Befehl ausführen.*make test/,
  });
  await expect(disclosure).toBeVisible();
  const row = disclosure.locator("xpath=ancestor::li[1]");
  await expect(row).toHaveCSS("border-left-width", "0px");
  expect((await disclosure.boundingBox())!.height).toBeLessThan(40);
  await expect(
    page.getByText("unique command stderr", { exact: true }),
  ).toBeHidden();
  await disclosure.click();
  await expect(
    page.getByText("unique command stderr", { exact: true }),
  ).toHaveCount(1);
  await expect(
    page.getByText("unique command stderr", { exact: true }),
  ).toBeVisible();
});

test("web search shows a readable list of linked sources", async ({ page }) => {
  const search = message("search-1", "tool", '{"status":"running"}', 1);
  search.callId = search.id;
  search.toolName = "web_search";
  search.wire = JSON.stringify({
    id: search.id,
    name: search.toolName,
    arguments: { query: "Port history" },
  });
  const messages = [search];
  const { refresh } = await fixture(page, messages);
  const step = page.getByRole("button", {
    name: /Im Web suchen.*Port history/,
  });
  await expect(step).toContainText("Arbeitet");

  messages[0] = {
    ...search,
    content: JSON.stringify({
      result: {
        source: "Example Search",
        results: [
          {
            title: "Port archive",
            url: "https://archive.example.org/timeline",
            snippet: "A short excerpt from the archive.",
          },
          {
            title: "Invalid address",
            url: "javascript:alert(1)",
            snippet: "Text is still readable.",
          },
        ],
      },
    }),
  };
  await refresh();

  await expect(step).toHaveCount(1);
  await expect(step).toContainText("Abgeschlossen");
  await step.click();
  const results = page.getByRole("list", { name: "Suchergebnisse" });
  await expect(results.getByRole("listitem")).toHaveCount(2);
  await expect(
    results.getByRole("link", { name: "Port archive" }),
  ).toHaveAttribute("href", "https://archive.example.org/timeline");
  await expect(
    results.getByText("archive.example.org", { exact: true }),
  ).toBeVisible();
  await expect(
    results.getByText("A short excerpt from the archive."),
  ).toBeVisible();
  await expect(results.getByRole("link")).toHaveCount(1);
  await expect(results.getByText("Invalid address")).toBeVisible();
});

for (const [locale, label] of [
  ["de", "Webseite abrufen"],
  ["en", "Fetch web page"],
] as const) {
  test(`web read uses the localized tool label (${locale})`, async ({
    page,
  }) => {
    await page.addInitScript(
      (locale) => localStorage.setItem("zentrale-locale", locale),
      locale,
    );

    const call = message("read-call", "assistant", "", 1);
    call.wire = JSON.stringify([
      {
        type: "function_call",
        call_id: "read-1",
        name: "web_read",
        arguments: '{"url":"https://example.org/"}',
      },
    ]);
    const result = message("read-result", "tool", '{"result":"Text"}', 2);
    result.callId = "read-1";
    result.toolName = "web_read";

    await fixture(page, [call, result]);
    await expect(
      page.getByRole("button", { name: new RegExp(label) }),
    ).toBeVisible();
  });
}

test("consecutive subagent questions have compact spacing and still expand", async ({
  page,
}) => {
  const questions = ["First question", "Second question"].map((title, index) =>
    message(
      `subagent-question-${index}`,
      "event",
      JSON.stringify({ kind: "subagent_question", question: { title } }),
      index + 1,
    ),
  );
  await fixture(page, questions);

  const first = page.getByRole("button", {
    name: /Rückfrage des Subagenten.*First question/,
  });
  const second = page.getByRole("button", {
    name: /Rückfrage des Subagenten.*Second question/,
  });
  await expect(first).toBeVisible();
  await expect(second).toBeVisible();
  const top = (await first.boundingBox())!;
  const bottom = (await second.boundingBox())!;
  expect(bottom.y - (top.y + top.height)).toBeLessThan(10);
  await first.click();
  await expect(first).toHaveAttribute("aria-expanded", "true");
});

test("goal creation describes its objective once and edit headers use relative paths", async ({
  page,
}) => {
  const call = message("goal-call", "assistant", "", 1);
  const objective = "Dieses Ziel nicht zweimal anzeigen";
  call.wire = JSON.stringify([
    {
      type: "function_call",
      call_id: "g",
      name: "create_goal",
      arguments: JSON.stringify({ objective }),
    },
  ]);
  const result = message(
    "goal-result",
    "tool",
    JSON.stringify({ result: { ...completed, objective, status: "active" } }),
    2,
  );
  result.callId = "g";
  result.toolName = "create_goal";
  const editCall = message("edit-call", "assistant", "", 3);
  editCall.wire = JSON.stringify([
    {
      type: "function_call",
      call_id: "p",
      name: "apply_patch",
      arguments: JSON.stringify({ input: "patch" }),
    },
  ]);
  const edit = message(
    "edit-result",
    "tool",
    JSON.stringify({ result: { files: [] } }),
    4,
  );
  edit.callId = "p";
  edit.toolName = "apply_patch";
  edit.changes = [
    {
      id: "edit",
      agentId: agent.id,
      messageId: edit.id,
      createdAt: edit.createdAt,
      path: `${project.directory}/frontend/tests/connection.spec.ts`,
      kind: "modified",
      patch: "@@ -1 +1 @@\n-old\n+new\n",
      added: 1,
      removed: 1,
      truncated: false,
      notice: "",
    },
  ];
  await fixture(page, [call, result, editCall, edit]);
  await page.getByRole("button", { name: /Ziel setzen/ }).click();
  await expect(page.getByText(objective, { exact: true })).toHaveCount(1);
  await page.getByRole("button", { name: /Dateien ändern/ }).click();
  await expect(
    page.getByText("frontend/tests/connection.spec.ts", { exact: true }),
  ).toBeVisible();
  await expect(
    page.getByText(`${project.directory}/frontend/tests/connection.spec.ts`, {
      exact: true,
    }),
  ).toHaveCount(0);
});

test("scrollback uses stable cursors and long transcripts keep expensive rendered rows bounded", async ({
  page,
}) => {
  const messages = Array.from({ length: 350 }, (_, index) =>
    message(
      `m-${index}`,
      index % 2 ? "assistant" : "user",
      `Nachricht ${index}\n\n` + "Längerer Markdown-Inhalt. ".repeat(20),
      index,
    ),
  );
  // The cursor follows server insertion order even if a delayed write carries
  // an earlier display timestamp. Sorting the visible messages must not skip pages.
  messages[300].createdAt = messages[0].createdAt;
  const state = await fixture(page, messages);
  await expect(page.getByText(/Nachricht 349/)).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Mehr anzeigen", exact: true }),
  ).toHaveCount(0);
  await expect
    .poll(() => page.locator("[data-transcript-item]").count())
    .toBe(100);
  expect(await page.locator('[data-rendered="true"]').count()).toBeLessThan(50);
  expect(state.cursors).toEqual([]);
  for (let pageIndex = 0; pageIndex < 3; pageIndex++) {
    // The first request should start well before the loaded history runs out.
    await page.evaluate((offset) => scrollTo(0, offset), pageIndex ? 0 : 850);
    await expect.poll(() => state.cursors.length).toBe(pageIndex + 1);
    await expect
      .poll(() => page.locator("[data-transcript-item]").count())
      .toBe(Math.min(350, 200 + pageIndex * 100));
  }
  expect(state.cursors).toEqual(["m-250", "m-150", "m-50"]);
  await page.evaluate(() => scrollTo(0, 0));
  await expect(page.getByText(/^Nachricht 0\n/)).toBeVisible();
  expect(await page.locator('[data-rendered="true"]').count()).toBeLessThan(50);
  await page.evaluate(() => scrollTo(0, document.documentElement.scrollHeight));
  await expect(page.getByText(/Nachricht 349/)).toBeVisible();
  expect(await page.locator('[data-rendered="true"]').count()).toBeLessThan(50);
});

const relativeReadPath = "backend/agent/vm_scope.go";
for (const { name, path, label } of [
  {
    name: "configured root",
    path: `${project.directory}/${relativeReadPath}`,
    label: relativeReadPath,
  },
  {
    name: "managed host root",
    path: `/home/gunter/.local/share/zentrale/projects/project-${project.id}/${relativeReadPath}`,
    label: relativeReadPath,
  },
  {
    name: "VM root",
    path: `/home/zentrale/project/${relativeReadPath}`,
    label: relativeReadPath,
  },
  { name: "already relative", path: relativeReadPath, label: relativeReadPath },
  { name: "outside project", path: "/etc/hosts", label: "/etc/hosts" },
  {
    name: "similar directory prefix",
    path: `${project.directory}-other/${relativeReadPath}`,
    label: `${project.directory}-other/${relativeReadPath}`,
  },
]) {
  test(`file reads display scoped paths: ${name}`, async ({ page }) => {
    const call = message("read-call", "assistant", "", 1);
    call.wire = JSON.stringify([
      {
        type: "function_call",
        call_id: "read",
        name: "read_file",
        arguments: JSON.stringify({ path }),
      },
    ]);
    // The content deliberately contains the absolute path: only its label is
    // presentation data; file contents and tool arguments must stay untouched.
    const content = `// Original source: ${path}\npackage agent\n`;
    const result = message(
      "read-result",
      "tool",
      JSON.stringify({ result: { path, content, offset: 1, totalLines: 2 } }),
      2,
    );
    result.callId = "read";
    result.toolName = "read_file";
    await fixture(page, [call, result]);
    await page.getByRole("button", { name: /Datei lesen/ }).click();
    await expect(
      page.locator("figcaption").getByText(label, { exact: true }),
    ).toBeVisible();
    const code = page.getByLabel(`Codeblock: ${label}`, { exact: true });
    await expect(code).toBeVisible();
    await expect(code).toContainText(path);
  });
}

const pythonScript =
  'def greet():\n    return "<img src=x onerror=alert(1)>"\n';
const shellScript = "printf '%s\\n' \"$HOME\"\n";

test("parent steering is collapsed like questions without redundant System headers", async ({
  page,
}) => {
  const guidance =
    "Bitte prüfe die unabhängige Implementierung.\n\n<img src=x onerror=alert(1)>";
  const event = message(
    "coordination",
    "event",
    JSON.stringify({
      kind: "agent_coordination",
      origin: "parent_agent",
      authorAgentId: "parent",
      recipientAgentId: agent.id,
      text: guidance,
      notice: "MODEL_ROUTING_NOTICE",
    }),
    1,
  );
  await fixture(page, [event]);

  const disclosure = page.getByRole("button", {
    name: "Anweisung des Hauptagenten",
    exact: true,
  });
  await expect(disclosure).toHaveAttribute("aria-expanded", "false");
  await expect(
    page.getByText("Bitte prüfe die unabhängige Implementierung.", {
      exact: true,
    }),
  ).toHaveCount(0);
  await expect(page.getByText("System", { exact: true })).toHaveCount(0);
  await expect(
    page.getByText("MODEL_ROUTING_NOTICE", { exact: true }),
  ).toHaveCount(0);

  await disclosure.click();
  await expect(
    page.getByText("Bitte prüfe die unabhängige Implementierung.", {
      exact: true,
    }),
  ).toBeVisible();
  await expect(page.locator("[data-message-id=coordination] img")).toHaveCount(
    0,
  );
  await disclosure.click();
  await expect(disclosure).toHaveAttribute("aria-expanded", "false");
});

test("subagent reports are individually expandable and render Markdown", async ({
  page,
}) => {
  const report = (id: string, text: string, minute: number) =>
    message(
      id,
      "event",
      JSON.stringify({
        kind: "subagent_report",
        agentId: "worker",
        text,
        notice: "MODEL_ROUTING_NOTICE",
      }),
      minute,
    );
  await fixture(page, [
    report("report-one", "**Unabhängig geprüft.**", 1),
    report("report-two", "Zweiter Bericht.", 2),
  ]);

  const first = page.locator('[data-message-id="report-one"]');
  const second = page.locator('[data-message-id="report-two"]');
  const label = { name: "Bericht des Subagenten", exact: true };
  const firstDisclosure = first.getByRole("button", label);
  const secondDisclosure = second.getByRole("button", label);
  const firstBody = first
    .locator("strong")
    .filter({ hasText: "Unabhängig geprüft." });
  const secondBody = second.getByText("Zweiter Bericht.");

  await expect(firstDisclosure).toHaveAttribute("aria-expanded", "false");
  await expect(secondDisclosure).toHaveAttribute("aria-expanded", "false");
  await expect(first.getByText("Unabhängig geprüft.")).toHaveCount(0);
  await expect(secondBody).toHaveCount(0);

  await firstDisclosure.focus();
  await firstDisclosure.press("Enter");
  await expect(firstDisclosure).toHaveAttribute("aria-expanded", "true");
  await expect(firstBody).toBeVisible();
  await expect(secondDisclosure).toHaveAttribute("aria-expanded", "false");
  await expect(secondBody).toHaveCount(0);

  await secondDisclosure.click();
  await expect(secondBody).toBeVisible();
  await expect(firstBody).toBeVisible();
  await expect(page.getByText("MODEL_ROUTING_NOTICE")).toHaveCount(0);
  await expect(page.getByText("subagent_report", { exact: true })).toHaveCount(
    0,
  );

  await firstDisclosure.click();
  await expect(firstDisclosure).toHaveAttribute("aria-expanded", "false");
  await expect(firstBody).toHaveCount(0);
  await expect(secondBody).toBeVisible();
});

for (const surface of ["command", "markdown", "file"] as const) {
  test(`embedded here-doc highlighting in ${surface}`, async ({
    page,
    context,
  }) => {
    const source = pythonHereDoc.replace(
      "print(result, flush=True)",
      'print("<img src=x onerror=alert(1)>", flush=True)',
    );
    let messages: Message[];

    if (surface === "markdown") {
      messages = [
        message(
          "embedded-message",
          "assistant",
          `\`\`\`shell\n${source}\`\`\``,
          1,
        ),
      ];
    } else {
      const call = message("embedded-call", "assistant", "", 1);
      const toolName = surface === "command" ? "exec_command" : "read_file";
      call.wire = JSON.stringify([
        {
          type: "function_call",
          call_id: "embedded",
          name: toolName,
          arguments: JSON.stringify(
            surface === "command" ? { cmd: source } : { path: "script.sh" },
          ),
        },
      ]);

      const content =
        surface === "command"
          ? { result: { job: { status: "completed", output: "" } } }
          : {
              result: {
                path: "script.sh",
                content: source,
                offset: 1,
                totalLines: source.split("\n").length,
              },
            };
      const result = message(
        "embedded-result",
        "tool",
        JSON.stringify(content),
        2,
      );
      result.callId = "embedded";
      result.toolName = toolName;
      messages = [call, result];
    }

    await fixture(page, messages);
    if (surface !== "markdown") {
      await page
        .getByRole("button", {
          name: surface === "command" ? /Befehl ausführen/ : /Datei lesen/,
        })
        .click();
    }

    const code = page
      .locator("pre")
      .filter({ hasText: "TMPDIR=/home/zentrale/scan-tmp" });
    await expect(
      code.locator(".hljs-keyword").filter({ hasText: /^def$/ }),
    ).toBeVisible();
    await expect(
      code.locator(".hljs-number").filter({ hasText: /^15$/ }),
    ).toBeVisible();
    await expect(code.locator("img")).toHaveCount(0);

    const expected =
      surface === "markdown" ? source.replace(/\n$/, "") : source;
    await expect.poll(() => code.textContent()).toBe(expected);

    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    await code
      .locator("..")
      .getByRole("button", { name: "Kopieren", exact: true })
      .click();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
      expected,
    );
  });
}

for (const nested of [false, true]) {
  test(`failed patch shows colored edits and counts ${nested ? "inside a tool batch" : "when denied"}`, async ({
    page,
    context,
  }) => {
    const patch = [
      "*** Begin Patch",
      "*** Update File: settings.txt",
      "@@",
      " +unchanged",
      "-old setting",
      "+new setting",
      "*** Add File: notes.txt",
      "+new note",
      "*** End Patch",
    ].join("\n");
    const error = "settings.txt: patch context did not match";
    const content = JSON.stringify({
      error: nested ? error : `auto-approval denied: ${error}`,
    });
    const call = message("failed-patch-call", "assistant", "", 1);
    const result = message(
      "failed-patch-result",
      "tool",
      nested ? "{}" : content,
      2,
    );
    result.callId = "failed-patch";
    result.toolName = nested ? "code_mode" : "apply_patch";
    call.wire = JSON.stringify([
      {
        type: "function_call",
        call_id: result.callId,
        name: result.toolName,
        arguments: JSON.stringify(
          nested ? { code: "print('batch')" } : { input: patch },
        ),
      },
    ]);
    if (nested) {
      result.activities = [
        {
          name: "apply_patch",
          arguments: JSON.stringify({ input: patch }),
          content,
          network: false,
          justification: "",
        },
      ];
      result.change = {
        id: "other-file",
        agentId: agent.id,
        messageId: result.id,
        createdAt: result.createdAt,
        path: "already-applied.txt",
        kind: "created",
        added: 1,
        removed: 0,
        truncated: false,
        notice: "",
        patch: "@@ -0,0 +1 @@\n+applied separately\n",
      };
    }

    await fixture(page, [call, result]);
    if (nested) {
      await page.getByRole("button", { name: /Werkzeuge kombinieren/ }).click();
      await expect(
        page.getByRole("region", {
          name: "Dateiänderungen: already-applied.txt",
        }),
      ).toBeVisible();
    }
    await page.getByRole("button", { name: /Dateien ändern/ }).click();

    const preview = page.getByLabel("Codeblock: Patch", { exact: true });
    const caption = preview.locator("..").locator("figcaption");
    await expect(caption.getByText("+2", { exact: true })).toBeVisible();
    await expect(caption.getByText("−1", { exact: true })).toBeVisible();
    await expect(preview.locator(".bg-success-soft")).toHaveText([
      "+new setting",
      "+new note",
    ]);
    await expect(preview.locator(".bg-danger-soft")).toHaveText([
      "-old setting",
    ]);
    await expect(page.getByText(error, { exact: true })).toBeVisible();

    if (!nested) {
      await context.grantPermissions(["clipboard-read", "clipboard-write"]);
      await caption.getByRole("button", { name: "Kopieren" }).click();
      expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
        patch,
      );
    }
  });
}

test("diff here-docs highlight both language versions independently", async ({
  page,
}) => {
  const call = message("embedded-patch-call", "assistant", "", 1);
  call.wire = JSON.stringify([
    {
      type: "function_call",
      call_id: "embedded-patch",
      name: "apply_patch",
      arguments: JSON.stringify({ input: "*** Begin Patch\n*** End Patch" }),
    },
  ]);

  const result = message("embedded-patch-result", "tool", "{}", 2);
  result.callId = "embedded-patch";
  result.toolName = "apply_patch";
  result.change = {
    id: "embedded-diff",
    agentId: agent.id,
    messageId: result.id,
    createdAt: result.createdAt,
    path: "script.sh",
    kind: "modified",
    added: 2,
    removed: 3,
    truncated: false,
    notice: "",
    patch:
      "@@ -1,4 +1,3 @@\n-python - <<'CODE'\n-def greet():\n-    return True\n+node - <<'CODE'\n+const answer = 42;\n CODE\n",
  };

  await fixture(page, [call, result]);
  await page.getByRole("button", { name: /Dateien ändern/ }).click();
  const diff = page.getByRole("region", {
    name: "Dateiänderungen: script.sh",
    exact: true,
  });
  await expect(
    diff.locator(".hljs-keyword").filter({ hasText: /^def$/ }),
  ).toBeVisible();
  await expect(
    diff.locator(".hljs-keyword").filter({ hasText: /^const$/ }),
  ).toBeVisible();
  await expect(
    diff.locator(".hljs-number").filter({ hasText: /^42$/ }),
  ).toBeVisible();
});

for (const { name, path, content, offset, tokenClass, token } of [
  {
    name: "env shebang without extension",
    offset: 1,
    path: "bin/launch",
    content: "#!/usr/bin/env bash\n" + shellScript,
    tokenClass: "hljs-built_in",
    token: "printf",
  },
  {
    name: "direct shebang overrides extension",
    offset: 1,
    path: "bin/launch.sh",
    content: "#!/usr/bin/python3.12\n" + pythonScript,
    tokenClass: "hljs-keyword",
    token: "def",
  },
  {
    name: "unknown shebang keeps extension",
    offset: 1,
    path: "bin/launch.py",
    content: "#!/opt/custom-wrapper\n" + pythonScript,
    tokenClass: "hljs-keyword",
    token: "def",
  },
  {
    name: "unknown shebang without extension stays plain",
    offset: 1,
    path: "bin/launch-unknown",
    content: "#!/opt/custom-wrapper\n" + pythonScript,
    tokenClass: "hljs-keyword",
    token: undefined,
  },
  {
    name: "later file excerpt is not an executable shebang",
    path: "bin/partial.py",
    content: "#!/usr/bin/env bash\n" + pythonScript,
    offset: 201,
    tokenClass: "hljs-keyword",
    token: "def",
  },
]) {
  test(`file reads highlight shebangs: ${name}`, async ({ page }) => {
    const call = message("read-call", "assistant", "", 1);
    call.wire = JSON.stringify([
      {
        type: "function_call",
        call_id: "read",
        name: "read_file",
        arguments: JSON.stringify({ path }),
      },
    ]);

    const result = message(
      "read-result",
      "tool",
      JSON.stringify({
        result: { path, content, offset, totalLines: offset + 2 },
      }),
      2,
    );
    result.callId = "read";
    result.toolName = "read_file";

    await fixture(page, [call, result]);
    await page.getByRole("button", { name: /Datei lesen/ }).click();
    const code = page.getByLabel(`Codeblock: ${path}`, { exact: true });
    await expect(code.locator(".syntax-highlight")).toBeVisible();
    await expect.poll(() => code.textContent()).toBe(content);
    await expect(code.locator("img")).toHaveCount(0);

    const tokens = code.locator(`.${tokenClass}`);
    if (token) {
      await expect(
        tokens.filter({ hasText: new RegExp(`^${token}$`) }),
      ).toBeVisible();
    } else {
      await expect(tokens).toHaveCount(0);
    }
  });
}

for (const { name, path, kind, patch, expected, absent } of [
  {
    name: "each version keeps its interpreter across hunks",
    kind: "modified",
    path: "launcher.sh",
    patch:
      "@@ -1 +1 @@\n-#!/usr/bin/env python3\n+#!/usr/bin/env bash\n" +
      "@@ -20,2 +20,2 @@\n-def old_value():\n-    return 1\n+printf hello\n+exit 0\n",
    expected: [
      ["hljs-keyword", "def"],
      ["hljs-built_in", "printf"],
    ],
    absent: [],
  },
  {
    name: "removed interpreter falls back independently",
    kind: "modified",
    path: "launcher.sh",
    patch:
      "@@ -1 +0,0 @@\n-#!/usr/bin/env python3\n" +
      "@@ -20 +19 @@\n-def old_value():\n+printf hello\n",
    expected: [
      ["hljs-keyword", "def"],
      ["hljs-built_in", "printf"],
    ],
    absent: [],
  },
  {
    name: "later hunk is not a file shebang",
    kind: "modified",
    path: "launcher.sh",
    patch:
      "@@ -20,2 +20,2 @@\n #!/usr/bin/env python3\n-echo old\n+def fake():\n",
    expected: [["hljs-built_in", "echo"]],
    absent: [["hljs-keyword", "def"]],
  },
  {
    name: "created extensionless script",
    kind: "created",
    path: "launcher",
    patch: "@@ -0,0 +1,2 @@\n+#!/usr/bin/env python3\n+def created():\n",
    expected: [["hljs-keyword", "def"]],
    absent: [],
  },
]) {
  test(`diff shebang highlighting: ${name}`, async ({ page }) => {
    const call = message("patch-call", "assistant", "", 1);
    call.wire = JSON.stringify([
      {
        type: "function_call",
        call_id: "patch",
        name: "apply_patch",
        arguments: JSON.stringify({ input: "*** Begin Patch\n*** End Patch" }),
      },
    ]);

    const result = message("patch-result", "tool", "{}", 2);
    result.callId = "patch";
    result.toolName = "apply_patch";
    result.change = {
      id: "shebang-diff",
      agentId: agent.id,
      messageId: result.id,
      createdAt: result.createdAt,
      path,
      kind,
      added: patch.split("\n").filter((line) => line.startsWith("+")).length,
      removed: patch.split("\n").filter((line) => line.startsWith("-")).length,
      truncated: false,
      notice: "",
      patch,
    };

    await fixture(page, [call, result]);
    await page.getByRole("button", { name: /Dateien ändern/ }).click();
    const diff = page.getByRole("region", {
      name: `Dateiänderungen: ${path}`,
      exact: true,
    });
    await expect(diff).toBeVisible();

    for (const [className, text] of expected) {
      await expect(
        diff
          .locator(`.${className}`)
          .filter({ hasText: new RegExp(`^${text}$`) }),
      ).toBeVisible();
    }

    for (const [className, text] of absent) {
      await expect(
        diff
          .locator(`.${className}`)
          .filter({ hasText: new RegExp(`^${text}$`) }),
      ).toHaveCount(0);
    }
  });
}
