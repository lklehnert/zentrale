// Runs only against a disposable test instance. No external model needed.
import { chromium, expect } from "@playwright/test";
import { randomUUID } from "node:crypto";
import { pathToFileURL } from "node:url";
import { twoPagePDF } from "../tests/fixtures/pdf.mjs";
import { gunzipSync } from "node:zlib";
import { strToU8, zipSync } from "fflate";

// Build a tiny Office workbook locally. No private documents or external editor.
function workbook() {
  const doc =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
  const sheet = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
  const rel = (type, part) =>
    strToU8(
      `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${doc}/${type}" Target="${part}"/></Relationships>`,
    );
  return Buffer.from(
    zipSync({
      "[Content_Types].xml":
        strToU8(`<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
    <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
    <Default Extension="xml" ContentType="application/xml"/>
    <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
    <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
    </Types>`),
      "_rels/.rels": rel("officeDocument", "xl/workbook.xml"),
      "xl/workbook.xml": strToU8(
        `<workbook xmlns="${sheet}" xmlns:r="${doc}"><sheets><sheet name="GPUI workbook" sheetId="1" r:id="rId1"/></sheets></workbook>`,
      ),
      "xl/_rels/workbook.xml.rels": rel("worksheet", "worksheets/sheet1.xml"),
      "xl/worksheets/sheet1.xml": strToU8(
        `<worksheet xmlns="${sheet}"><sheetData><row r="1"><c r="A1"><v>123.45</v></c></row></sheetData></worksheet>`,
      ),
    }),
  );
}

const port = Number(process.argv[2]);
if (!Number.isInteger(port) || port < 1 || port > 65535)
  throw new Error("Usage: node scripts/gpui-smoke.mjs <local test port>");

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM_PATH,
  args: [
    "--enable-unsafe-swiftshader",
    "--use-angle=swiftshader",
    "--disable-webgpu",
  ],
});
try {
  const context = await browser.newContext({
    baseURL: "http://127.0.0.1:" + port,
    viewport: { width: 1140, height: 736 },
  });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  async function graphql(query, variables) {
    const response = await page.request.post("/graphql", {
      data: { query, variables },
    });
    const { data, errors } = await response.json();
    if (errors?.length) throw new Error(errors[0].message);
    return data;
  }

  expect((await graphql("{status{needsSetup}}")).status.needsSetup).toBe(true);
  const wasm = page.waitForResponse((r) => r.url().endsWith(".wasm"));
  await page.goto("/");
  const classic = await page.request.get("/classic/");
  expect(await classic.text()).toContain('id="root"');
  expect(await page.locator('link[rel="manifest"]').getAttribute("href")).toBe(
    "/manifest.webmanifest",
  );
  const headers = (await wasm).headers();
  expect(headers["content-type"]).toBe("application/wasm");
  expect(headers["content-encoding"]).toBe("gzip");
  const appearance = page.locator("#login-display");
  await appearance
    .getByRole("combobox", { name: "Sprache" })
    .selectOption({ label: "English" });
  await expect(
    page.getByRole("heading", { name: "Set up Zentrale" }),
  ).toBeVisible();
  await appearance
    .getByRole("combobox", { name: "Theme" })
    .selectOption({ label: "Dark" });
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await appearance
    .getByRole("combobox", { name: "Language" })
    .selectOption({ label: "Deutsch" });
  const password = randomUUID();
  await page.locator('[name="password"]').fill(password);
  await page.locator('[name="confirm"]').fill("different");
  await page.getByRole("button", { name: "Weiter", exact: true }).click();
  await expect(page.locator("#panel").getByRole("alert")).toContainText(
    "stimmen nicht überein",
  );
  await page.locator('[name="confirm"]').fill(password);
  await page.getByRole("button", { name: "Weiter", exact: true }).click();
  await page.locator('[name="identity.name"]').fill("Browser Test");
  await page.locator('[name="identity.email"]').fill("browser@example.test");
  await page.getByRole("button", { name: "Einrichtung abschließen" }).click();
  await expect(page.locator("canvas")).toBeVisible({ timeout: 30000 });
  expect(
    (await graphql("{commitIdentity{name email}}")).commitIdentity,
  ).toEqual({ name: "Browser Test", email: "browser@example.test" });
  if (process.argv.includes("--migrated")) {
    const { recentMessages } = await graphql(
      'query{recentMessages(agentId:"legacy-chat"){id content}}',
    );
    expect(recentMessages).toContainEqual({
      id: "m",
      content: "Before migration",
    });
    await page.keyboard.press("Control+k");
    const finder = page.getByRole("textbox", {
      name: "Aktionen und Unterhaltungen suchen",
    });
    await expect(finder).toBeFocused();
    await finder.fill("reviewer");
    await expect(page.getByRole("option", { name: /reviewer/ })).toBeVisible();
    await finder.press("Enter");
    await expect(page).toHaveURL(/#\/chats\/reviewer$/);
    const log = page.getByRole("list", { name: "Freigabeprüfungen" });
    const entries = log.locator(":scope > li");
    await expect(entries).toHaveCount(2);
    await expect(entries.first()).toContainText("Keine Freigabe erfasst");
    await expect(entries.last()).toContainText("Abgelehnt");
    await expect(log).not.toContainText("Genehmigt");
    await expect(log).toContainText("Not permitted");
    await entries
      .last()
      .getByRole("button", { name: "Anfrage ansehen" })
      .click();
    await expect(entries.last().locator("pre")).toHaveText("echo audit");
    await page.keyboard.press("Escape");
    await page.goto("/#/chats/legacy-chat");
    const composer = page.getByRole("textbox", { name: "Nachricht" });
    await expect(composer).toBeVisible({ timeout: 30000 });
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await composer.press("ArrowUp");
    await expect(composer).toHaveValue("Before migration");
    await composer.press("ArrowDown");
    await expect(composer).toHaveValue("");
    await composer.fill("Entwurf nach Neuladen");
    await page.reload();
    await expect(composer).toHaveValue("Entwurf nach Neuladen", {
      timeout: 30000,
    });
    await composer.press("ArrowUp");
    await expect(composer).toHaveValue("Entwurf nach Neuladen");
    await composer.fill("  /side nur im RAM");
    expect(
      await page.evaluate(() => JSON.stringify(sessionStorage)),
    ).not.toContain("nur im RAM");
    await page.reload();
    await expect(composer).toBeVisible({ timeout: 30000 });
    await expect(composer).toHaveValue("");
    await composer.fill("/appearance");
    await composer.press("Enter");
    const display = page.getByRole("dialog", {
      name: "Darstellung und Sprache",
    });
    const language = display.getByRole("combobox", {
      name: /Sprache|Language/,
    });
    await language.selectOption({ label: "English" });
    await expect(page.locator("html")).toHaveAttribute("lang", "en");
    await page
      .getByRole("combobox", { name: "Theme" })
      .selectOption({ label: "Light" });
    await page
      .getByRole("switch", { name: "Show diagnostics in activity logs" })
      .check();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await page.getByRole("button", { name: "Close", exact: true }).click();
    await expect(
      page.getByRole("textbox", { name: "Message", exact: true }),
    ).toBeVisible();
    await page.keyboard.press("Control+k");
    const quick = page.getByRole("textbox", {
      name: "Search actions and conversations",
    });
    await quick.fill("/appearance");
    await quick.press("Enter");
    await expect(page.getByRole("switch")).toBeChecked();
    await page.getByRole("switch").uncheck();
    await page
      .getByRole("combobox", { name: "Language" })
      .selectOption({ label: "Deutsch" });
    await page.keyboard.press("Escape");
    await composer.fill("Unsent draft");
    await composer.press("Meta+k");
    await finder.fill("/activity");
    await expect(
      page.getByRole("option", { name: /\/activity/ }),
    ).toBeVisible();
    await finder.press("Enter");
    await expect(composer).toHaveValue("Unsent draft");
    const activity = page.getByRole("dialog");
    await expect(activity).toContainText("echo imported-command");
    await expect(activity).toContainText("imported-result");
    const patch = page.locator("#controls .file-diff");
    await expect(patch.locator("tbody tr")).toHaveCount(80);
    await expect(patch.locator(".removed td").first()).toHaveText("8");
    await patch
      .getByRole("button", { name: "Weitere Zeilen" })
      .scrollIntoViewIfNeeded();
    await expect(patch.locator(".added")).toHaveCount(87);
    await expect(
      patch.locator(".added").last().locator("td").nth(1),
    ).toHaveText("104");
    await expect(patch).toContainText("<img src=x>");
    await expect(patch.locator("img")).toHaveCount(0);
    await page.keyboard.press("Escape");
    await composer.fill("/ssh");
    await composer.press("Enter");
    const agentKeys = page.getByRole("dialog");
    const primary = agentKeys.getByRole("textbox").first();
    await expect(primary).toHaveValue(/^ssh-mldsa44-ed25519 /);
    const originalKey = await primary.inputValue();
    await agentKeys.locator('[name="compatible"]').check();
    await page.locator("#apply").click();
    await expect(agentKeys.getByRole("textbox").nth(1)).toHaveValue(
      /^ecdsa-sha2-nistp521 /,
    );
    await expect(primary).toHaveValue(originalKey);
    await page.keyboard.press("Escape");
    const requested = [];
    await page.route("**/workspace-file/chat/legacy-chat?*", (route) => {
      const params = new URL(route.request().url()).searchParams;
      requested.push([...params]);
      const body =
        {
          "docs/start.md":
            "# Einstieg\n\n[Weiter](details/info.md#L3)\n\n[Ausbruch](../../secret.txt)\n\n![Lokal](img.png)\n\n<img src=/unexpected>",
          "docs/details/info.md":
            "# Details\n\n## Abschnitt\n\n[Text](../notes.txt:2)\n\n[Bericht](../paper.pdf)",
          "docs/paper.pdf": twoPagePDF(),
          "docs/notes.txt": "eins\r\nzwei\r\ndrei",
          "docs/img.png": Buffer.from(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
            "base64",
          ),
        }[params.get("path")] ?? "Inhalt der Arbeitsdatei";
      return route.fulfill({
        body,
        contentType:
          params.get("preview") === "image"
            ? "image/png"
            : params.get("preview") === "pdf"
              ? "application/pdf"
              : "text/plain",
      });
    });
    await composer.fill("/file");
    await composer.press("Enter");
    const file = page.getByRole("dialog");
    await file.locator("[name=path]").fill("../anderer-chat");
    await page.locator("#apply").click();
    await expect(file).toContainText("Gib einen Pfad");
    await file.locator("[name=path]").fill("docs/Übersicht #2.txt");
    await page.locator("#apply").click();
    await expect(file).toContainText("Inhalt der Arbeitsdatei");
    expect(requested).toEqual([
      [
        ["path", "docs/Übersicht #2.txt"],
        ["preview", "text"],
      ],
    ]);
    await expect(
      file.getByRole("link", { name: "Herunterladen" }),
    ).toHaveAttribute(
      "href",
      "/workspace-file/chat/legacy-chat?path=docs%2F%C3%9Cbersicht+%232.txt",
    );
    await page.keyboard.press("Escape");
    await composer.fill("/file");
    await composer.press("Enter");
    await file.locator("[name=path]").fill("docs/start.md");
    await page.locator("#apply").click();
    await expect(file.getByRole("heading", { name: "Einstieg" })).toBeVisible();
    await expect(file.getByRole("link", { name: "Ausbruch" })).toHaveCount(0);
    await expect(file.locator("img")).toHaveCount(1);
    await expect(file.locator("img")).toHaveJSProperty("naturalWidth", 1);
    await file.getByRole("link", { name: "Weiter" }).click();
    await expect(file.locator('[data-line="3"]')).toHaveText("Abschnitt");
    await file.getByRole("link", { name: "Text" }).click();
    await expect(file.locator('mark[data-line="2"]')).toHaveText("zwei");
    await page.keyboard.press("Escape");
    await expect(file.getByRole("link", { name: "Text" })).toBeFocused();
    const report = file.getByRole("link", { name: "Bericht" });
    await report.click();
    const pdf = file.frameLocator("iframe");
    await expect(
      pdf.locator('.page[data-page-number="1"] canvas').first(),
    ).toBeVisible();
    await expect(file.locator("iframe")).not.toHaveAttribute("inert");
    await pdf.locator("#next").click();
    await expect(pdf.locator("#pageNumber")).toHaveValue("2");
    await page.keyboard.press("Escape");
    await expect(report).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(file.getByRole("link", { name: "Weiter" })).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(file).toHaveCount(0);
    expect(
      requested.slice(1).map((items) => Object.fromEntries(items)),
    ).toEqual([
      { path: "docs/start.md", preview: "text" },
      { path: "docs/img.png", preview: "image" },
      { path: "docs/details/info.md", preview: "text" },
      { path: "docs/notes.txt", preview: "text" },
      { path: "docs/paper.pdf", preview: "pdf" },
    ]);
    const sent = [];
    let shells = 0;
    await page.routeWebSocket("**/terminal/chat/legacy-chat*", (socket) => {
      shells++;
      const params = new URL(socket.url()).searchParams;
      expect([...params.keys()].sort()).toEqual(["cols", "rows"]);
      socket.onMessage((raw) => {
        const frame = JSON.parse(String(raw));
        if (frame.type === "input") {
          sent.push(Buffer.from(frame.data, "base64").toString());
          socket.close();
        }
      });
      socket.send(JSON.stringify({ type: "status", status: "ready" }));
      socket.send(Buffer.from("standalone-shell\\r\\n"));
    });
    await composer.fill("/terminal");
    await composer.press("Enter");
    const shell = page.getByRole("dialog", { name: "VM-Terminal" });
    await expect(shell.getByRole("group")).toContainText("standalone-shell");
    await page.keyboard.type("x");
    await expect(shell.locator("output")).toContainText(
      "unerwartet unterbrochen",
    );
    expect(sent).toEqual(["x"]);
    expect(shells).toBe(1);
    await shell.getByRole("button", { name: "Schließen" }).click();
    const questions = [];
    let sideClosed = 0;
    await page.routeWebSocket("**/side/legacy-chat", (socket) => {
      socket.onClose(() => sideClosed++);
      socket.onMessage((raw) => {
        const { id, text } = JSON.parse(String(raw));
        questions.push(text);
        socket.send(
          JSON.stringify({ type: "done", id, text: "Nur im Fenster." }),
        );
      });
      socket.send(JSON.stringify({ type: "ready", readOnly: true }));
    });
    const dimensions = page.viewportSize();
    await page.setViewportSize({ width: 1120, height: 736 });
    await composer.fill("/side Abseits vom Verlauf");
    await composer.press("Enter");
    const side = page.locator("#side-draft");
    await expect(side).toBeVisible();
    await expect(composer).toHaveValue("");
    await expect.poll(() => questions.length).toBe(1);
    await composer.fill("Entwurf");
    await page.setViewportSize({ width: 390, height: 809 });
    await expect(composer).toBeHidden();
    await side.fill("Noch etwas");
    await side.press("Enter");
    await expect
      .poll(() => questions)
      .toEqual(["Abseits vom Verlauf", "Noch etwas"]);
    await side.press("Escape");
    await expect(side).toBeHidden();
    await expect.poll(() => sideClosed).toBe(1);
    await expect(composer).toHaveValue("Entwurf");
    await page.setViewportSize(dimensions);
    await composer.fill("/status");
    await composer.press("Enter");
    const goal = page.getByRole("region", { name: "Zielstatus" });
    await expect(goal).toContainText("Verify imported output");
    await expect(goal).toContainText("First run succeeded");
    await expect(
      goal.getByRole("button", { name: "Ziel fortsetzen" }),
    ).toBeVisible();
    await goal.getByRole("button", { name: "Ziel verwerfen" }).click();
    await expect(goal).toContainText("Verworfen");
    await expect(goal.getByRole("button")).toHaveCount(0);
    await page.keyboard.press("Escape");
    await composer.fill("/usage");
    await composer.press("Enter");
    await expect(page.getByRole("dialog")).toContainText("Letzte Modellrunden");
    await page.keyboard.press("Escape");
    await composer.fill("/report");
    await composer.press("Enter");
    await expect(page.locator("[data-usage-day]")).toHaveCount(30);
    await page.getByLabel("Von (UTC)").fill("2024-02-28");
    await page.getByLabel("Bis (exklusiv)").fill("2024-03-01");
    await expect(page.locator("[data-usage-day]")).toHaveCount(2);
    await expect(page.locator("[data-usage-day]").last()).toHaveAttribute(
      "data-usage-day",
      "2024-02-29",
    );
    await page.keyboard.press("Escape");
    await composer.fill("/new");
    await composer.press("Enter");
    const start = page.getByRole("dialog", { name: "Neuer Agent" });
    await expect(start).toBeVisible();
    const directory = start.getByRole("combobox", {
      name: "Arbeitsverzeichnis",
    });
    await expect(directory.locator("option:checked")).toHaveText(
      "Eigenes Verzeichnis",
    );
    const branch = start.getByRole("checkbox");
    await expect(branch).toBeDisabled();
    await directory.selectOption({ index: 0 });
    await branch.check();
    await directory.selectOption({ label: "Eigenes Verzeichnis" });
    await expect(branch).not.toBeChecked();
    await expect(branch).toBeDisabled();
    await page.locator("#apply").click();
    await expect(start).toBeHidden();
    await expect(page).toHaveURL(/#\/chats\/(?!legacy-chat)[\w-]+$/);
    const id = page.url().split("/").at(-1);
    const { conversation } = await graphql(
      "query($id:String!){conversation(id:$id){agent{id projectId taskWorktreeId approverId}}}",
      { id },
    );
    expect(conversation.agent).toMatchObject({
      id,
      projectId: "",
      approverId: "",
    });
    expect(conversation.agent.taskWorktreeId).toBeFalsy();
  }
  const { createConversation: first } = await graphql(
    "mutation{createConversation{id}}",
  );
  const url = "/#/chats/" + first.id;
  await page.goto(url);
  const draft = page.getByRole("textbox", { name: "Nachricht" });
  await expect(draft).toBeVisible({ timeout: 30000 });
  await expect(page.locator("canvas")).toBeVisible();
  await expect(draft).toHaveAttribute("data-conversation", first.id);
  {
    // An HTTP proxy can go away while the subscription socket stays open.
    // Never send the next draft with a retried receipt.
    const owner = (await graphql("{status{user{id}}}")).status.user.id;
    const outboxKey = "zentrale:outgoing-inputs:" + owner;
    const pending = () =>
      page.evaluate(
        (k) => JSON.parse(localStorage.getItem(k) ?? "[]"),
        outboxKey,
      );
    const attempts = [];
    const outage = async (route) => {
      const request = route.request();
      const { query, variables } = request.postDataJSON();
      if (!query.includes("submitInput(")) return route.fallback();
      expect(request.headers()["x-zentrale-account"]).toBe(owner);
      attempts.push(variables);
      if (attempts.length === 1)
        return route.fulfill({ status: 502, body: "Bad gateway" });
      return route.fulfill({
        json: {
          data: {
            submitInput: { id: variables.id, agentId: variables.agentId },
          },
        },
      });
    };
    await page.route("**/graphql", outage);
    await draft.fill("Probe nach Verbindungsabbruch");
    await draft.press("Control+Enter");
    await expect(draft).toHaveValue("");
    await draft.fill("Nicht mitsenden");
    await expect.poll(() => attempts.length).toBe(2);
    expect(attempts[0]).toMatchObject({
      agentId: first.id,
      mode: "queue",
      text: "Probe nach Verbindungsabbruch",
    });
    expect(attempts[1]).toEqual(attempts[0]);
    await expect.poll(pending).toEqual([]);
    await expect(draft).toHaveValue("Nicht mitsenden");
    await page.unroute("**/graphql", outage);
    await page.reload();
    await expect(draft).toHaveValue("Nicht mitsenden", { timeout: 30000 });
  }
  const text = "Entwurf im ersten Gespräch";
  await draft.fill(text);
  const uploads = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && request.url().includes("/attachments/"))
      uploads.push(new URL(request.url()));
  });
  const file = {
    name: "Daten & März #1.xlsx",
    mimeType: "application/octet-stream",
    buffer: workbook(),
  };
  const bill = {
    name: "Preise.X84",
    mimeType: "application/xml",
    buffer: Buffer.from(
      '<GAEB><Award><DP>84</DP><AwardInfo><Cur>EUR</Cur></AwardInfo><BoQ><BoQInfo><Name>Ausbau</Name></BoQInfo><BoQBody><Itemlist><Item RNoPart="1"><Qty>1.0</Qty><IT>121.49</IT><Description><OutlTxt>Wände</OutlTxt><DetailTxt><p><strong>Innenputz</strong><img src="https://example.test/never"/></p></DetailTxt></Description></Item></Itemlist></BoQBody></BoQ></Award></GAEB>',
    ),
  };
  // The text area is visible just before the first canvas frame is drawn.
  await expect(async () => {
    const chooser = page.waitForEvent("filechooser", { timeout: 1500 });
    await page.mouse.click(336, 684, { delay: 75 });
    await (await chooser).setFiles([file, bill]);
  }).toPass({ timeout: 10000 });

  // The new-chat action is drawn on GPUI's canvas.
  await page.mouse.click(128, 92, { delay: 75 });
  await page.waitForURL(
    (u) => u.hash.startsWith("#/chats/") && !u.hash.endsWith(first.id),
  );
  await expect(draft).toHaveValue("");
  await expect(draft).toBeVisible();
  await page.goBack();
  await expect(page).toHaveURL(url);
  await expect(draft).toHaveValue(text);
  expect(uploads).toHaveLength(0);

  // Private data is confined to this socket, even with a regular file and
  // draft already selected. Codex may update a tool after steering.
  const sent = [];
  const outbound = [];
  await page.context().route("https://example.test/**", (route) => {
    outbound.push(route.request().url());
    return route.fulfill({ body: "Synthetic page" });
  });
  const result =
    "## Kurze Übersicht\n\n**Alle** Ergebnisse mit `Code` und [Link](https://example.test/bericht).\n\n| Messung | Zeit |\n| --- | --- |\n| Abfragen | 1 ms |\n\n```rust\nlet antwort = 42;\n```\n\n![Bild](https://example.test/image.png)";
  let effort;
  let privateSources = [];
  let deliver;
  await page.routeWebSocket("**/private-chat", (socket) => {
    const reply = (v) => socket.send(JSON.stringify(v));
    deliver = reply;
    socket.onMessage((raw) => {
      const item = JSON.parse(String(raw));
      if (item.type === "activity") return;
      if (item.type === "repository") {
        privateSources = item.remove
          ? []
          : [{ url: item.text, readOnly: !item.writable }];
        reply({ type: "repository", accepted: true, sources: privateSources });
        return;
      }
      if (item.type === "ssh") {
        reply({
          type: "ssh",
          accepted: true,
          key: "ephemeral-demo",
          compatiblePublicKey: item.compatible ? "compatible-demo" : "",
        });
        return;
      }
      if (item.type === "thinking") {
        effort = item.text;
        reply({ type: "thinking", accepted: true, effort });
        return;
      }
      sent.push(item);
      reply({ type: "accepted", id: item.id });
      const final = item.type === "steer";
      reply({
        type: "tool",
        id: "t",
        activity: {
          name: "run_code",
          arguments: '{"command":"echo xyz"}',
          content: final
            ? '{"result":"private-test-result"}'
            : '{"status":"running"}',
        },
      });
      if (!final) reply({ type: "retry" });
      if (final) {
        reply({ type: "resuming" });
        reply({ type: "delta", id: "a", text: "Laufender Entwurf" });
        reply({ type: "message", id: "a", text: result });
        reply({ type: "done", text: result });
      }
    });
    reply({
      type: "ready",
      model: "m",
      search: "off",
      vm: true,
      effort: "high",
      levels: ["low", "high"],
    });
  });
  const click = async (x, y) => page.mouse.click(x, y, { delay: 100 });
  await expect(async () => {
    await click(133, 138);
    await expect(draft).toHaveAttribute("spellcheck", "false", {
      timeout: 1500,
    });
  }).toPass({ timeout: 10000 });
  await expect(draft).toHaveValue("");
  await draft.fill("/ssh");
  await draft.press("Enter");
  await expect(page.getByRole("dialog")).toContainText("ephemeral-demo");
  await page.locator('[name="compatible"]').check();
  await page.locator("#apply").click();
  await expect(page.getByRole("dialog")).toContainText("compatible-demo");
  await expect(page.getByRole("dialog")).toContainText("ephemeral-demo");
  await page.keyboard.press("Escape");
  // Account browsing supplies only an address. The selected private
  // repository is sent to the ephemeral socket, never to a mutation.
  let privateBrowse = true;
  const gitQuery = async (route) => {
    const { query, variables } = route.request().postDataJSON();
    if (query.includes("gitConnections{")) {
      expect(query).not.toMatch(/clientId|privateNetwork|clientSecret/);
      return route.fulfill({
        json: {
          data: {
            gitConnections: [
              {
                id: "forge",
                kind: "forgejo",
                name: "Werkstatt",
                connected: true,
                userName: "demo",
              },
            ],
          },
        },
      });
    }
    if (query.includes("gitRepositories(")) {
      expect(variables).toEqual({
        id: "forge",
        deployKeys: false,
        search: expect.stringMatching(/^(demo)?$/),
        offset: variables.offset,
      });
      const more = variables.offset === 0;
      if (!more) expect(variables.search).toBe("demo");
      const name = more ? "first" : privateBrowse ? "private" : "regular";
      return route.fulfill({
        json: {
          data: {
            gitRepositories: {
              items: [
                {
                  fullName: "demo/" + name,
                  sshUrl: "git@example.test:demo/" + name + ".git",
                  private: true,
                },
              ],
              hasMore: more,
              nextOffset: 50,
            },
          },
        },
      });
    }
    if (privateBrowse) expect(query).not.toContain("setConversationRepository");
    return route.fallback();
  };
  const gitSelection = async (name) => {
    await draft.fill("/add-repo");
    await draft.press("Enter");
    await page.getByRole("button", { name: "Git-Konto durchsuchen" }).click();
    await expect(
      page.getByRole("heading", { name: "Git-Konto", exact: true }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Git-Verbindungen verwalten" }),
    ).toHaveCount(privateBrowse ? 0 : 1);
    await page.locator("#apply").click();
    await page.locator("[name=search]").fill("demo");
    await expect(
      page.getByRole("button", { name: "Liste aktualisieren" }),
    ).toHaveCount(privateBrowse ? 0 : 1);
    await expect(
      page.getByRole("button", { name: "Repository erstellen" }),
    ).toHaveCount(privateBrowse ? 0 : 1);
    const options = page.locator("#catalog-results");
    await expect(options).toContainText("demo/first");
    await page
      .getByRole("button", { name: "Mehr anzeigen", exact: true })
      .click();
    await expect(options).toContainText("demo/" + name);
    await options.selectOption({ index: 1 });
    await page.locator("#apply").click();
    await expect(page.locator("[name=url]")).toHaveValue(
      "git@example.test:demo/" + name + ".git",
    );
    await expect(page.locator("[name=writable]")).not.toBeChecked();
  };
  await page.route("**/graphql", gitQuery);
  await gitSelection("private");
  await page.locator("#apply").click();
  await expect.poll(() => privateSources.length).toBe(1);
  await draft.fill("/remove-repo");
  await draft.press("Enter");
  await expect(page.locator('[name="url"]')).toContainText("demo/private.git");
  await page.locator("#apply").click();
  await expect.poll(() => privateSources.length).toBe(0);
  await page.unroute("**/graphql", gitQuery);
  privateBrowse = false;
  await draft.fill("/thinking");
  await draft.press("Enter");
  await page.locator('[name="effort"]').selectOption({ label: "low" });
  await page.locator("#apply").click();
  await expect.poll(() => effort).toBe("low");
  await draft.fill("private-test");
  await draft.press("Enter");
  await expect.poll(() => sent.length).toBe(1);
  await draft.press("ArrowUp");
  await expect(draft).toHaveValue("private-test");
  await draft.press("ArrowDown");
  await expect(draft).toHaveValue("");
  expect(
    await page.evaluate(() => JSON.stringify([localStorage, sessionStorage])),
  ).not.toContain("private-test");
  const privatePicker = page.waitForEvent("filechooser");
  await click(328, 680);
  await (
    await privatePicker
  ).setFiles({
    name: "private.txt",
    mimeType: "text/plain",
    buffer: Buffer.from("abc"),
  });
  await expect(async () => {
    await click(981, 589);
    await expect(page.locator("#controls pre")).toHaveText("abc", {
      timeout: 1200,
    });
  }).toPass({ timeout: 8000 });
  expect(sent).toHaveLength(1);
  expect(uploads).toHaveLength(0);
  await page.keyboard.press("Escape");
  await draft.fill("change");
  await draft.press("Enter");
  await expect
    .poll(() => sent.map((v) => v.type))
    .toEqual(["question", "steer"]);
  expect(sent[1].file).toEqual({ name: "private.txt", data: "YWJj" });
  await expect(draft).toHaveValue("");
  await draft.fill("/activity");
  await draft.press("Enter");
  await expect(page.locator("#controls summary")).toHaveText(
    "Befehl ausführen",
  );
  await page.locator("#controls summary").click();
  await expect(page.getByRole("dialog")).toContainText("private-test-result");
  await expect(page.getByRole("dialog").locator("pre")).toHaveText("echo xyz");
  await expect(page.getByRole("dialog")).not.toContainText('"result":');
  await expect(page.getByRole("dialog")).not.toContainText(
    '"status":"running"',
  );
  await page.keyboard.press("Escape");
  // Rich text stays local. A code selection includes no Markdown fences.
  await page.mouse.move(650, 430);
  await page.mouse.wheel(0, 1200);
  await expect(async () => {
    await click(1033, 497);
    await expect(page.locator("#controls textarea")).toHaveValue(
      "let antwort = 42;",
      { timeout: 1200 },
    );
  }).toPass({ timeout: 8000 });
  await page.keyboard.press("Escape");
  const literal = '<img src="https://example.test/no"> Test äöü';
  deliver({
    type: "file",
    file: {
      name: "private.html",
      mimeType: "text/html; charset=utf-8",
      data: Buffer.from(literal).toString("base64"),
    },
  });
  await expect(async () => {
    await page.mouse.move(640, 350);
    await page.mouse.wheel(0, 1200);
    await click(320, 578);
    await expect(page.locator("#controls pre")).toHaveText(literal, {
      timeout: 1200,
    });
  }).toPass({ timeout: 8000 });
  expect(outbound).toEqual([]);
  await page.keyboard.press("Escape");
  const privateReads = [];
  const fileRequest = (r) => {
    if (r.url().includes("/attachments/")) privateReads.push(r.url());
  };
  page.on("request", fileRequest);
  deliver({
    type: "file",
    file: {
      name: bill.name,
      mimeType: bill.mimeType,
      data: bill.buffer.toString("base64"),
    },
  });
  await expect(async () => {
    await page.mouse.move(640, 350);
    await page.mouse.wheel(0, 1200);
    await click(320, 578);
    await expect(page.locator("#controls .gaeb")).toContainText("Innenputz", {
      timeout: 1200,
    });
  }).toPass({ timeout: 8000 });
  await expect(page.locator("#controls img")).toHaveCount(0);
  expect(outbound).toEqual([]);
  expect(privateReads).toEqual([]);
  page.off("request", fileRequest);
  await page.keyboard.press("Escape");
  await expect(async () => {
    await click(1062, 33);
    await expect(draft).toHaveValue(text, { timeout: 1500 });
  }).toPass({ timeout: 10000 });
  expect(uploads).toHaveLength(0);
  await expect(page.locator("#controls")).toBeEmpty();
  expect(
    await page.evaluate(() => JSON.stringify([localStorage, sessionStorage])),
  ).not.toContain("private-test");

  // The host never receives a connection attempt. The first, invalid
  // configuration must be rejected in the browser without a request.
  await graphql("mutation{generateSSHKey(personal:true){id}}");
  let saves = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/graphql") && r.postData()?.includes("saveMachine"))
      saves++;
  });
  await page.mouse.click(124, 605, { delay: 120 });
  await expect(async () => {
    await page.mouse.click(125, 278, { delay: 85 });
    await expect(
      page.getByRole("heading", { name: "Persönliche SSH-Schlüssel" }),
    ).toBeVisible({ timeout: 1500 });
  }).toPass({ timeout: 10000 });
  const personalKey = page.getByRole("dialog");
  await personalKey.locator("select").selectOption({ index: 2 });
  await personalKey.getByRole("button", { name: "Weiter" }).click();
  await expect(personalKey.getByRole("textbox")).toHaveValue(
    /^ssh-mldsa44-ed25519 /,
  );
  await personalKey.getByRole("button", { name: "Umbenennen" }).click();
  await personalKey
    .getByLabel("Name", { exact: true })
    .fill(" smoke personal ");
  await personalKey.getByRole("button", { name: "Speichern" }).click();
  await expect(personalKey).toBeHidden();
  const labels = await graphql(
    "{local:sshKeys(personal:true){name} global:sshKeys{name}}",
  );
  expect(labels.local).toEqual([{ name: "smoke personal" }]);
  expect(labels.global).toEqual([]);
  await expect(async () => {
    await page.mouse.click(125, 322, { delay: 85 });
    await expect(
      page.getByRole("heading", { name: "Meine Maschinen und Pools" }),
    ).toBeVisible({ timeout: 1500 });
  }).toPass({ timeout: 10000 });
  await page.getByRole("button", { name: "Weiter" }).click();
  const field = (key) => page.locator('[name="input.' + key + '"]');
  await field("name").fill("Testmaschine");
  await field("host").fill("127.0.0.1");
  await field("user").fill("test");
  await field("port").fill("1");
  await page.getByRole("button", { name: "Weiter" }).click();
  await field("keyId").selectOption({ label: "smoke personal" });
  await page.getByRole("button", { name: "Weiter" }).click();
  await page.getByRole("button", { name: "Erweiterte Einstellungen" }).click();
  await field("gpuDevices").fill("1234:00:22.0");
  const save = page.getByRole("button", { name: "Speichern" });
  await save.click();
  await expect(page.locator("#panel").getByRole("alert")).toContainText("PCI");
  expect(saves).toBe(0);
  await field("gpuDevices").fill("0000:01:0D.2");
  await save.click();
  await expect(page.getByRole("dialog")).toBeHidden();
  expect(saves).toBe(1);
  const scope = await graphql(
    "{machines(personal:true){gpuDevices} global:machines{id}}",
  );
  expect(scope.global).toEqual([]);
  expect(scope.machines).toEqual([{ gpuDevices: ["0000:01:0d.2"] }]);

  await click(125, 322);
  await personalKey
    .locator("select")
    .selectOption({ label: "Pool hinzufügen" });
  await page.getByRole("button", { name: "Weiter" }).click();
  await expect(personalKey.locator(".monaco-editor")).toBeVisible();
  await save.click();
  await expect(personalKey).toBeHidden();
  const pools = await graphql(
    "{local:pools(personal:true){id name keyId} global:pools{id}}",
  );
  expect(pools.global).toEqual([]);
  expect(pools.local).toHaveLength(1);
  expect(pools.local[0].name).toBe("Rechenpool");
  expect(pools.local[0].keyId).toBeGreaterThan(0);
  await graphql('mutation($id:String!){deleteResource(kind:"pool",id:$id)}', {
    id: pools.local[0].id,
  });

  // Check OAuth configuration against this account's real encrypted store.
  // Never start the external login or send any credentials to a provider.
  await click(120, 196);
  await page.getByRole("button", { name: "Hugging Face", exact: true }).click();
  await page.getByRole("tab", { name: "Browser-Anmeldung" }).click();
  const client = page.getByLabel("Hugging-Face-OAuth-Client-ID");
  await client.fill("local-browser-client");
  const isPublic = page.getByLabel("Öffentliche OAuth-App ohne Client-Secret");
  await isPublic.uncheck();
  const secret = page.getByLabel("Hugging-Face-OAuth-Client-Secret");
  await secret.fill("discard-before-save");
  await isPublic.check();
  await expect(secret).toBeHidden();
  await isPublic.uncheck();
  await expect(secret).toHaveValue("");
  await isPublic.check();
  await page.getByRole("button", { name: "OAuth-App speichern" }).click();
  await expect(
    page.getByRole("button", { name: "Mit Hugging Face anmelden" }),
  ).toBeEnabled();
  expect(
    (
      await graphql(
        "{huggingFaceConnection{oauthClientId oauthConfidential connected}}",
      )
    ).huggingFaceConnection,
  ).toEqual({
    oauthClientId: "local-browser-client",
    oauthConfidential: false,
    connected: false,
  });
  await client.clear();
  await page.getByRole("button", { name: "OAuth-App speichern" }).click();
  await expect(
    page.getByRole("button", { name: "Mit Hugging Face anmelden" }),
  ).toBeDisabled();
  await page.keyboard.press("Escape");

  // Set up an account, change its label without reading back the key, then
  // select the local model for private sessions only. No inference is run.
  await page.mouse.move(110, 391);
  await page.mouse.wheel(0, 1300);
  const openAdmin = async (y, name) => {
    await expect(async () => {
      await click(120, y);
      await expect(
        page.getByRole("heading", { name, exact: true }),
      ).toBeVisible({ timeout: 1500 });
    }).toPass({ timeout: 10000 });
  };
  const apply = page.locator("#apply");
  const heading = async (name) => {
    await apply.click();
    await expect(
      page.getByRole("heading", { name, exact: true }),
    ).toBeVisible();
  };
  const service = async (label) => {
    await openAdmin(434, "Wissen und Dienste");
    await page.locator("[name=selection]").selectOption({ label });
    await heading(label);
  };
  const submitDialog = async () => {
    await apply.click();
    await expect(page.getByRole("dialog")).toBeHidden();
  };
  await service("Wissensbasis");
  const document = {
    name: "Prüfung & Grenzen.md",
    mimeType: "text/markdown",
    buffer: Buffer.from("# Hallo\n\nEine Testdatei.\n"),
  };
  await page.locator("#panel input[type=file]").setInputFiles(document);
  const fileLink = page.getByRole("link", { name: "Pr_fung___Grenzen.md" });
  await expect(fileLink).toBeVisible();
  const {
    shortChatDocuments: [doc],
  } = await graphql("{shortChatDocuments{id name size}}");
  expect(doc.name).toBe("Pr_fung___Grenzen.md");
  expect(doc.size).toEqual(document.buffer.length);
  const getDocument = page.waitForEvent("download");
  await fileLink.click();
  const localDocument = await getDocument;
  expect(localDocument.suggestedFilename()).toBe(doc.name);
  const { readFile } = await import("node:fs/promises");
  expect(await readFile(await localDocument.path())).toEqual(document.buffer);
  await page.getByRole("button", { name: "Entfernen", exact: true }).click();
  await expect(
    page.getByRole("heading", { name: "Nachschlagewerk entfernen" }),
  ).toBeVisible();
  await heading("Wissensbasis");
  await page.keyboard.press("Escape");
  expect(
    (await graphql("{shortChatDocuments{id}}")).shortChatDocuments,
  ).toEqual([]);

  await service("Dateifreigaben");
  await page.getByRole("button", { name: "Freigabe hinzufügen" }).click();
  await field("name").fill("Testfreigabe");
  await field("endpoint").fill("https://example.test/dav");
  await field("root").fill("/home/{username}");
  await page.locator("[name=password]").fill("fake-pass");
  await expect(apply).toBeDisabled();
  await expect(
    graphql(
      "mutation($input:FileShareConfigInput!){saveFileShare(input:$input){id}}",
      {
        input: {
          name: "Invalid",
          protocol: "webdav",
          endpoint: "https://example.test/dav",
          restricted: true,
          userIds: [],
        },
      },
    ),
  ).rejects.toThrow("select at least one");
  await page.locator("[name=selected]").first().check();
  await heading("Dateifreigaben");
  const listShares = async () =>
    (await graphql("{fileShares{id restricted userIds excludedUserIds}}"))
      .fileShares;
  const [share] = await listShares();
  expect(share.restricted).toBe(true);
  expect(share.userIds).toHaveLength(1);
  expect(share.excludedUserIds).toEqual([]);
  await page
    .getByRole("button", { name: /Testfreigabe.*Ausgewählte Benutzer/ })
    .click();
  await expect(page.locator("[name=password]")).toHaveValue("");
  await expect(page.locator("[name=selected]").first()).toBeChecked();
  await field("endpoint").fill("https://other.example.test/dav");
  await apply.click();
  await expect(page.locator("#panel").getByRole("alert")).toContainText(
    "re-enter",
  );
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Entfernen", exact: true }).click();
  await expect(
    page.getByRole("heading", { name: "Freigabe für alle entfernen?" }),
  ).toBeVisible();
  await heading("Dateifreigaben");
  await submitDialog();
  expect(await listShares()).toEqual([]);

  await service("E-Mail");
  await field("allowedDomains").fill("example.test");
  await field("aliasesOnly").check();
  await page.locator("[name=mappings]").fill("test@example.test");
  await apply.click();
  await expect(page.locator("#panel").getByRole("alert")).toContainText(
    "trennen",
  );
  await page.locator("[name=mappings]").fill("test@example.test = admin");
  await page.locator("[name=password]").fill("test-secret");
  await submitDialog();
  await service("E-Mail");
  await expect(page.locator("[name=password]")).toHaveValue("");
  await expect(page.locator("[name=mappings]")).toHaveValue(
    "test@example.test = admin",
  );
  await field("folder").fill("Archive");
  await submitDialog();
  const mailSettings = async () =>
    (await graphql("{shortChatEmailSettings{enabled passwordSet folder}}"))
      .shortChatEmailSettings;
  expect(await mailSettings()).toEqual({
    enabled: false,
    passwordSet: true,
    folder: "Archive",
  });
  await service("E-Mail");
  await page.locator("[name=clearPassword]").check();
  await submitDialog();
  expect((await mailSettings()).passwordSet).toBe(false);

  await openAdmin(214, "Humanizer");
  await page
    .locator("[name=source]")
    .selectOption({ label: "Hugging Face Space" });
  await heading("Hugging Face Space");
  await field("spaceUrl").fill("https://team-writer.hf.space");
  await field("spaceBatch").check();
  await heading("Humanizer");
  await expect(
    page.getByText("https://team-writer.hf.space/predict"),
  ).toBeVisible();
  expect(
    (await graphql("{humanizerSettings{spaceBatch}}")).humanizerSettings
      .spaceBatch,
  ).toBe(true);
  await page.locator("[name=source]").selectOption({ label: "Deaktivieren" });
  await heading("Humanizer deaktivieren?");
  await heading("Humanizer");
  await expect(page.getByText("Ausgeschaltet", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");

  const globalAccounts = () => openAdmin(258, "Globale Anbieter");
  const providerCard = page.locator("[data-provider-account]");
  const providerMenu = providerCard.getByRole("button", {
    name: /^Aktionen für /,
  });
  await globalAccounts();
  await page.getByRole("button", { name: "Provider hinzufügen" }).click();
  await expect(
    page.getByRole("heading", { name: "Provider konfigurieren" }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Erweiterte Einstellungen" }).click();
  await field("name").fill("Testanbieter");
  await field("baseUrl").fill("http://127.0.0.1:18842");
  await field("credential").fill("gpui-test");
  await save.click();
  await expect(page.getByRole("dialog")).toBeHidden();
  await globalAccounts();
  await expect(
    providerCard.getByRole("heading", { name: "Testanbieter" }),
  ).toBeVisible();
  await providerMenu.press("Enter");
  await page.keyboard.press("Escape");
  await expect(providerMenu).toBeFocused();
  await providerMenu.click();
  await page.getByRole("menuitem", { name: "Bearbeiten", exact: true }).click();
  await expect(
    page.getByRole("heading", { name: "Provider konfigurieren" }),
  ).toBeVisible();
  await expect(field("credential")).toHaveValue("");
  await field("name").fill("Umbenannt");
  await save.click();
  await expect(page.getByRole("dialog")).toBeHidden();
  const account = (await graphql("{providers{id name}}")).providers[0];
  expect(account.name).toBe("Umbenannt");
  await graphql("mutation($id:String!){refreshModels(providerId:$id)}", {
    id: account.id,
  });
  await globalAccounts();
  await expect(
    providerCard.getByRole("heading", { name: "Umbenannt" }),
  ).toBeVisible();
  await providerCard.getByRole("button", { name: "Modelle ansehen" }).click();
  const prices = page.getByRole("region", {
    name: "Sprachmodelle",
    exact: true,
  });
  await expect(prices.getByRole("heading")).toHaveCount(1);
  await expect(prices.getByText("Kein TEE-Nachweis")).toBeVisible();
  const catalogActions = prices.getByRole("button", { name: /^Aktionen für / });
  let testCalls = 0;
  const testConnection = async (route) => {
    const { query, variables } = route.request().postDataJSON();
    if (!query.includes("testProvider(")) return route.fallback();
    expect(variables).toEqual({
      providerId: account.id,
      modelId: "fixture-main",
    });
    await route.fulfill({
      json: { data: { testProvider: ++testCalls === 2 } },
    });
  };
  await page.route("**/graphql", testConnection);
  for (const status of [
    "Verbindung fehlgeschlagen",
    "Verbindung erfolgreich",
  ]) {
    await catalogActions.click();
    await prices.getByRole("menuitem", { name: "Modell testen" }).click();
    await expect(prices.getByText(status)).toBeVisible();
  }
  expect(testCalls).toBe(2);
  await page.unroute("**/graphql", testConnection);
  await catalogActions.press("Enter");
  await expect(
    prices.getByRole("menuitem", { name: "Modell testen" }),
  ).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(
    prices.getByRole("menuitem", { name: "Metadaten ergänzen" }),
  ).toBeFocused();
  await page.keyboard.press("Enter");
  await field("contextWindow").fill("32768");
  await field("inputPrice").fill("0.00125");
  await field("pricesKnown").check();
  await save.click();
  await expect(prices.getByText("0,00125", { exact: true })).toBeVisible();
  await expect(catalogActions).toBeFocused();
  await submitDialog();
  await graphql("mutation($id:String!){refreshModels(providerId:$id)}", {
    id: account.id,
  });
  const price = await graphql(
    'query($id:String!){model(providerId:$id,modelId:"fixture-main"){contextWindow inputPrice pricesKnown metadataEstimated}}',
    { id: account.id },
  );
  expect(price.model).toEqual({
    contextWindow: 32768,
    inputPrice: 0.00125,
    pricesKnown: true,
    metadataEstimated: true,
  });
  const openPolicy = async () => {
    await globalAccounts();
    await providerMenu.click();
    await page.getByRole("menuitem", { name: "Modellfreigabe" }).click();
    await expect(
      page.getByRole("heading", { name: "Modellfreigabe" }),
    ).toBeVisible();
  };
  await openPolicy();
  await expect(field("models")).toBeHidden();
  await field("restricted").check();
  await field("models").fill("nicht-im-katalog");
  await save.click();
  await expect(page.locator("#panel").getByRole("alert")).toContainText(
    "nicht-im-katalog",
  );
  await field("models").fill(" fixture-main \n\nfixture-main");
  await save.click();
  await expect(page.getByRole("dialog")).toBeHidden();
  const restrictions = await graphql(
    "query($id:String!){modelPolicy(providerId:$id){restricted models}}",
    { id: account.id },
  );
  expect(restrictions.modelPolicy).toEqual({
    restricted: true,
    models: ["fixture-main"],
  });
  const policies =
    "{modelPresetPolicy{revision configured presets{modelId} defaults{main{modelId}}}}";
  const revision = (await graphql(policies)).modelPresetPolicy.revision;
  await openAdmin(346, "Modellfreigaben und Standards");
  await page
    .getByRole("button", { name: "Modell freigeben", exact: true })
    .click();
  await expect(page.getByRole("listbox").getByRole("option")).toContainText(
    "fixture-main",
  );
  await apply.click();
  await page.getByRole("button", { name: "Auswahl übernehmen" }).click();
  const defaultModel = page.getByRole("combobox", {
    name: "Standardmodell",
    exact: true,
  });
  await defaultModel.selectOption({ index: 1 });
  await submitDialog();
  expect((await graphql(policies)).modelPresetPolicy).toEqual({
    revision: revision + 1,
    configured: true,
    presets: [{ modelId: "fixture-main" }],
    defaults: { main: { modelId: "fixture-main" } },
  });
  await openAdmin(302, "Private Chats");
  await heading("Modellkatalog");
  await page.locator("[name=search]").fill("fixture-main");
  await expect(page.locator("[name=selection] option")).toHaveCount(1);
  await page.locator("[name=selection]").waitFor();
  await heading("Private Chats");
  await page
    .locator('[name="choice.reasoningLevel"]')
    .selectOption({ label: "medium" });
  const searchChoice = page.locator('select[name="search"]');
  await searchChoice.selectOption({ label: "Parallel · EU" });
  const searchKey = page.locator('input[name="key"]');
  await searchKey.fill("discard-on-provider-change");
  await searchChoice.selectOption({ label: "Tinfoil · TEE" });
  await expect(searchKey).toHaveValue("");
  await expect(searchKey).toHaveAttribute("required", "");
  await searchChoice.selectOption({ label: "Aus" });
  await expect(searchKey).toBeHidden();
  await save.click();
  await expect(page.getByRole("dialog")).toBeHidden();
  const config = async () =>
    (
      await graphql(
        "{privateChatSettings{model{modelId reasoningLevel providerKind}}}",
      )
    ).privateChatSettings.model;
  expect(await config()).toEqual({
    modelId: "fixture-main",
    reasoningLevel: "medium",
    providerKind: "openai",
  });
  await openPolicy();
  await expect(field("models")).toHaveValue("fixture-main");
  await field("restricted").uncheck();
  await expect(field("models")).toBeHidden();
  await save.click();
  await expect(page.getByRole("dialog")).toBeHidden();
  await openAdmin(302, "Private Chats");
  await page
    .locator("[name=source]")
    .selectOption({ label: "Private Chats deaktivieren" });
  await heading("Private Chats deaktivieren?");
  await apply.click();
  await expect(page.getByRole("dialog")).toBeHidden();
  expect((await config()).modelId).toBe("");

  await page.mouse.click(124, 605, { delay: 100 });
  await expect(draft).toHaveValue(text);
  const command = async (name) => {
    await draft.fill(name);
    await draft.press("Enter");
    await expect(page.getByRole("dialog")).toBeVisible();
  };
  const submitForm = async () => {
    await page.locator("#apply").click();
    await expect(page.getByRole("dialog")).toBeHidden();
  };
  await command("/model");
  const source = page.locator("[name=source]");
  await expect(source.locator("option")).toHaveCount(1);
  await expect(source).toContainText("fixture-main");
  await expect(source).toContainText("Kein TEE-Nachweis");
  await source.selectOption({ index: 0 });
  await heading("Denkaufwand");
  await page
    .locator('[name="choice.reasoningLevel"]')
    .selectOption({ label: "high" });
  await heading("Modelle der Unterhaltung");
  await expect(
    page.getByRole("group", { name: "Aktives Modell" }),
  ).toContainText("high");
  await page.keyboard.press("Escape");
  await command("/approver");
  const review = page.getByRole("group", { name: "Aktives Prüfmodell" });
  await expect(review).toContainText("low");
  await expect(review).toContainText("fixture-main");
  await page.keyboard.press("Escape");
  // An unplaced chat must not provision a VM to read Git status.
  await command("/diff");
  await expect(page.getByRole("dialog")).toContainText(
    "configured machine or pool",
  );
  await submitForm();
  {
    const review = "**/workspace-changes/" + first.id + "*";
    const path = "repo/notes #1 & draft.txt";
    let revision = 1;
    const received = [];
    const handleFeedback = async (route) => {
      const { query, variables } = route.request().postDataJSON();
      if (!query.includes("submitInput(")) return route.fallback();
      received.push(variables);
      await route.fulfill({
        json:
          received.length === 1
            ? { errors: [{ message: "Keine Empfangsbestätigung" }] }
            : { data: { submitInput: { id: variables.id } } },
      });
    };
    await page.route("**/graphql", handleFeedback);
    await page.route(review, (route) => {
      const params = new URL(route.request().url()).searchParams;
      expect(route.request().method()).toBe("GET");
      if (params.has("path")) {
        expect(params.get("path")).toBe(path);
        return route.fulfill({
          json: {
            diff: {
              id: "snapshot-" + revision,
              path,
              patch:
                "@@ -6 +8 @@\n-previous\n+" +
                (revision === 1 ? "<img src=x>" : "updated") +
                "\n",
              added: 1,
              removed: 1,
            },
          },
        });
      }
      return route.fulfill({
        json: {
          files: [{ repository: "repo", path }],
          repositories: [
            {
              path: "repo",
              branch: "main",
              canPush: true,
              pushTarget: "origin/main",
              revision: "a".repeat(64),
            },
          ],
        },
      });
    });
    await command("/diff");
    await page.getByRole("option", { name: path }).click();
    const diff = page.locator("#review-file .file-diff");
    await expect(diff).toContainText("<img src=x>");
    await expect(diff.locator("img")).toHaveCount(0);
    await expect(page.locator("#review-actions button")).toHaveCount(0);
    await page.getByRole("button", { name: "Neue Zeile 8" }).click();
    await page
      .getByPlaceholder("Zeile kommentieren …")
      .fill("Bitte diesen Text prüfen.");
    await page.getByRole("button", { name: "Kommentar hinzufügen" }).click();
    revision++;
    await page
      .getByRole("button", { name: "Aktualisieren", exact: true })
      .click();
    await expect(diff).toContainText("updated");
    const send = page.getByRole("button", {
      name: "Review als Nachricht senden",
    });
    await send.click();
    await expect(page.locator("#panel").getByRole("alert")).toHaveText(
      "Keine Empfangsbestätigung",
    );
    await send.click();
    await expect(page.getByRole("dialog")).toBeHidden();
    expect(received).toHaveLength(2);
    expect(received[1]).toEqual(received[0]);
    expect(received[0]).toMatchObject({
      agentId: first.id,
      mode: "queue",
      attachmentIds: [],
    });
    expect(received[0].text).toContain("new:8 · diff snapshot-1");
    expect(received[0].text).toContain('Reviewed line: "<img src=x>"');
    expect(received[0].text).not.toContain("updated");
    await page.unroute("**/graphql", handleFeedback);
    await page.unroute(review);
  }
  await command("/machine");
  await page
    .locator('[name="target"]')
    .selectOption({ label: "Testmaschine · Maschine" });
  await submitForm();
  await command("/add-repo");
  await page.getByRole("button", { name: "Git-Konto durchsuchen" }).click();
  await page
    .getByRole("button", { name: "Git-Verbindungen verwalten" })
    .click();
  await page.getByRole("button", { name: "Forgejo hinzufügen" }).click();
  await expect(
    page.getByRole("heading", { name: "Git-Verbindung einrichten" }),
  ).toBeVisible();
  await expect(page.getByText(/breiten Account-Zugriff/)).toBeVisible();
  await field("name").fill("Testkonto");
  await field("baseUrl").fill("https://git.example.test");
  await field("clientId").fill("fixture-id");
  await field("clientSecret").fill("fake-client-secret");
  await page
    .getByRole("button", { name: "Nur speichern", exact: true })
    .click();
  await expect(
    page.getByRole("heading", { name: "Gespeichert", exact: true }),
  ).toBeVisible();
  await submitDialog();
  const accounts = (await graphql("{gitConnections{kind configured clientId}}"))
    .gitConnections;
  expect(accounts).toContainEqual({
    kind: "forgejo",
    configured: true,
    clientId: "fixture-id",
  });
  // Forgejo creates a local PKCE transaction. Never follow the external
  // link. Cancel from a second client and require the live subscription
  // to retire the link without a manual check or a second HTTP request.
  await command("/add-repo");
  await page.getByRole("button", { name: "Git-Konto durchsuchen" }).click();
  await page
    .getByRole("button", { name: "Git-Verbindungen verwalten" })
    .click();
  const forgejo = page
    .getByRole("article")
    .filter({ hasText: "Testkonto · git.example.test" });
  await expect(forgejo).toContainText("https://git.example.test");
  const started = page.waitForResponse(
    (r) =>
      r.url().endsWith("/graphql") &&
      r.request().postData()?.includes("beginGitLogin("),
  );
  await forgejo.getByRole("button", { name: "Verbinden", exact: true }).click();
  await expect(
    page.getByRole("heading", { name: "Git verbinden", exact: true }),
  ).toBeVisible();
  const exchange = await started;
  const { connectionId } = exchange.request().postDataJSON().variables;
  const loginId = (await exchange.json()).data.beginGitLogin.id;
  const authLink = page.getByRole("link", { name: /Anmeldeseite öffnen/ });
  await expect(authLink).toHaveAttribute(
    "href",
    /^https:\/\/git\.example\.test\/login\/oauth\/authorize\?/,
  );
  await graphql(
    "mutation($account:String!,$id:String!){cancelGitLogin(connectionId:$account,loginId:$id)}",
    { account: connectionId, id: loginId },
  );
  await expect(page.locator("#panel").getByRole("alert")).toContainText(
    "Git login cancelled",
  );
  await expect(authLink).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.route("**/graphql", gitQuery);
  await gitSelection("regular");
  await page.locator("[name=writable]").check();
  await submitForm();
  await page.unroute("**/graphql", gitQuery);
  await command("/remove-repo");
  await expect(page.locator("[name=url]")).toContainText(
    "demo/regular.git · Lesen und Schreiben",
  );
  await submitForm();
  for (const url of ["https://example.test/a", "git@example.test:org/b.git"]) {
    await command("/add-repo");
    await page.locator('[name="url"]').fill(url);
    await submitForm();
  }
  await command("/remove-repo");
  await submitForm();
  const configured = await graphql(
    "query($id:String!){agent(id:$id){executionTarget repositories{url readOnly}}}",
    { id: first.id },
  );
  expect(configured.agent.executionTarget).toMatch(/^machine:/);
  expect(configured.agent.repositories).toEqual([
    { url: "git@example.test:org/b.git", readOnly: true },
  ]);
  await command("/machine");
  await page
    .locator('[name="target"]')
    .selectOption({ label: "Serverstandard" });
  await submitForm();
  await draft.fill(text);
  await page.setViewportSize({ width: 390, height: 809 });
  await draft.press("Shift+Enter");
  await expect(draft).toHaveValue(text + "\n");
  const submitted = page.waitForResponse(
    (r) =>
      r.url().endsWith("/graphql") &&
      r.request().postData()?.includes("submitInput"),
  );
  await draft.press("Enter");
  const response = await submitted;
  const receipt = await response.json();
  expect(receipt.data?.submitInput.id).toBeTruthy();
  await expect(draft).toHaveValue("");
  const { attachmentIds } = response.request().postDataJSON().variables;
  expect(attachmentIds).toHaveLength(2);
  const path = "/attachments/" + first.id + "/" + attachmentIds[0];
  expect(uploads).toHaveLength(2);
  expect(uploads[0].pathname).toBe(path);
  expect(uploads[0].searchParams.get("name")).toBe(file.name);
  // The receipt confirms submission. The worker appends to history asynchronously.
  await expect
    .poll(
      async () => {
        const { recentMessages } = await graphql(
          "query($id:String!){recentMessages(agentId:$id){attachments{id name size}}}",
          { id: first.id },
        );
        return recentMessages.flatMap((m) => m.attachments);
      },
      { timeout: 10000 },
    )
    .toEqual([
      { id: attachmentIds[0], name: file.name, size: file.buffer.length },
      { id: attachmentIds[1], name: bill.name, size: bill.buffer.length },
    ]);
  const download = await page.request.get(path + "?download=1");
  expect(download.ok()).toBe(true);
  expect(download.headers()["content-disposition"]).toMatch(/^attachment/);
  expect(await download.body()).toEqual(file.buffer);
  const offlineFile = page.waitForEvent("download", { timeout: 15000 });
  await draft.fill("/export");
  await draft.press("Enter");
  const savedPage = await offlineFile;
  expect(savedPage.suggestedFilename()).toMatch(/\.html$/);
  const viewer = await browser.newPage({ offline: true });
  const requests = [];
  viewer.on("request", (r) => {
    if (/^https?:/.test(r.url())) requests.push(r.url());
  });
  viewer.on("pageerror", (error) => errors.push(error.message));
  // Chromium infers the MIME type of a file URL from its extension.
  const offlinePath = (await savedPage.path()) + ".html";
  await savedPage.saveAs(offlinePath);
  await viewer.goto(pathToFileURL(offlinePath).href);
  const encoded = await viewer.locator("#transcript-data").textContent();
  const archive = JSON.parse(
    gunzipSync(Buffer.from(encoded, "base64")).toString(),
  );
  expect(archive.threads.map((t) => t.id)).toEqual([first.id]);
  expect(
    Buffer.from(archive.attachments[first.id][attachmentIds[0]], "base64"),
  ).toEqual(file.buffer);
  await expect(viewer.locator("main")).toContainText(text);
  await expect(viewer.getByRole("link", { name: file.name })).toHaveAttribute(
    "download",
    file.name,
  );
  expect(requests).toEqual([]);
  await viewer.close();
  if (process.argv.includes("--office")) {
    await page.setViewportSize({ width: 1140, height: 736 });
    await page.reload();
    await expect(draft).toHaveAttribute("data-conversation", first.id, {
      timeout: 30000,
    });
    const frame = page.locator("#panel iframe");
    await expect(async () => {
      await click(326, 217);
      await expect(frame).toHaveAttribute("sandbox", "allow-scripts", {
        timeout: 1200,
      });
    }).toPass({ timeout: 10000 });
    await expect(frame).toBeVisible({ timeout: 30000 });
    await expect(
      page
        .frameLocator("#panel iframe")
        .getByText("GPUI workbook", { exact: true })
        .filter({ visible: true })
        .first(),
    ).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(frame).toHaveCount(0);
    const gaeb = page.getByRole("table", { name: "Leistungsverzeichnis" });
    await expect(async () => {
      await click(326, 257);
      await expect(gaeb).toBeVisible({ timeout: 1200 });
    }).toPass({ timeout: 10000 });
    await expect(gaeb).toContainText("121,49 €");
    await expect(gaeb.locator("strong")).toHaveText("Innenputz");
    await expect(gaeb.locator("img")).toHaveCount(0);
    await page.keyboard.press("Escape");
    await expect(gaeb).toHaveCount(0);
    await page.setViewportSize({ width: 390, height: 809 });
  }
  // Old links resolve through membership checks, then use the same chat and
  // draft as a direct agent link. The fixture never launches a remote task.
  const key = (await graphql("mutation{generateSSHKey{id}}")).generateSSHKey;
  const machine = (
    await graphql(
      "mutation($input:MachineInput!){saveMachine(input:$input){id}}",
      {
        input: {
          name: "Archiv",
          host: "127.0.0.1",
          port: 1,
          user: "test",
          keyId: key.id,
        },
      },
    )
  ).saveMachine;
  const group = (
    await graphql(
      "mutation($input:ProjectInput!){saveProject(input:$input){id}}",
      {
        input: { id: "history", name: "Archiv", machineIds: [machine.id] },
      },
    )
  ).saveProject;
  const saved = (
    await graphql(
      'mutation($id:String!,$main:ModelChoiceInput!){createConversation(workspaceId:$id,name:"Verlauf",choice:$main){id}}',
      {
        id: group.id,
        main: {
          providerId: account.id,
          modelId: "fixture-main",
          reasoningLevel: "low",
        },
      },
    )
  ).createConversation;
  const old = "/#/projects/" + group.id;
  const canonical = "/#/chats/" + saved.id;
  await page.goto(old);
  await expect(page).toHaveURL(canonical);
  await expect(draft).toBeVisible();
  await expect(draft).toHaveAttribute("data-conversation", saved.id);
  // Both entry points use the same Rust dialog. Start with read-only
  // access and remove it through the other client without a page reload.
  const other = await context.newPage();
  other.on("pageerror", (error) => errors.push(error.message));
  await other.goto("/classic/#/admin-settings/accounts");
  await other.getByRole("button", { name: "Benutzer hinzufügen" }).click();
  const panel = other.locator("#panel");
  await panel.getByLabel("Benutzername").fill("guest");
  await panel.getByLabel("Passwort").fill(randomUUID());
  await panel.getByLabel("USD pro Monat").fill("0.25");
  await panel.getByLabel("Tokens pro Monat").fill("1000");
  await panel.locator("#apply").click();
  await expect(panel).toHaveCount(0);
  await expect(other.getByText("@guest")).toBeVisible();
  const user = (
    await graphql("{users{id username monthlyTokenLimit monthlyCostLimit}}")
  ).users.find((u) => u.username === "guest");
  expect(user).toMatchObject({
    monthlyTokenLimit: 1000,
    monthlyCostLimit: 0.25,
  });
  await other.getByRole("button", { name: "Maschinenfreigaben" }).click();
  await panel.getByRole("checkbox", { name: /Archiv/ }).check();
  await panel.locator("#apply").click();
  await expect(panel).toHaveCount(0);
  expect(
    (
      await graphql("query($id:String!){targetGrants(userId:$id)}", {
        id: user.id,
      })
    ).targetGrants,
  ).toEqual(["machine:" + machine.id]);
  const members = async () =>
    (
      await graphql(
        "query($id:String!){conversationShares(agentId:$id){username permission partial}}",
        { id: saved.id },
      )
    ).conversationShares;
  await draft.fill("/share");
  await draft.press("Enter");
  await page.locator("#apply").click();
  await page.locator('#panel [name="username"]').fill("guest");
  await expect(
    page.locator('#panel select[name="mode"] option:checked'),
  ).toHaveText("Nur lesen");
  await page.locator("#apply").click();
  await expect(page.locator("#panel")).toBeHidden();
  expect(await members()).toEqual([
    { username: "guest", permission: "reader", partial: false },
  ]);
  await other.goto("/classic/#/projects/" + group.id + "?agent=" + saved.id);
  await expect(
    other.getByRole("button", { name: "Projektaktionen", exact: true }),
  ).toBeVisible();
  await other.goto("/classic" + canonical);
  await other
    .getByRole("button", { name: "Projektaktionen", exact: true })
    .click();
  await other
    .getByRole("menuitem", { name: "Unterhaltung teilen", exact: true })
    .click();
  await other
    .locator('#panel select[name="selection"]')
    .selectOption({ index: 1 });
  await other.locator("#apply").click();
  await other
    .locator('#panel select[name="mode"]')
    .selectOption({ label: "Zugriff entfernen" });
  await other.locator("#apply").click();
  await expect(other.locator("#panel")).toHaveCount(0);
  expect(await members()).toEqual([]);
  await other.goto("/classic/#/projects");
  const actions = other.getByRole("button", {
    name: "Aktionen für Archiv",
    exact: true,
  });
  await actions.click();
  await other
    .getByRole("menuitem", { name: "Archivieren", exact: true })
    .click();
  await expect(
    other.getByRole("dialog", { name: "Archiv archivieren" }),
  ).toContainText("Git-Arbeitskopien");
  await other.keyboard.press("Escape");
  await expect(other.locator("#panel")).toHaveCount(0);
  await other.close();
  await draft.fill("Gemeinsamer Entwurf");
  await page.goto(url);
  await expect(draft).toHaveValue("");
  await page.goto(old + "?agent=" + saved.id);
  await expect(page).toHaveURL(canonical);
  await expect(draft).toHaveValue("Gemeinsamer Entwurf");
  // Resume the same PTY after a dropped connection. Confirmed keystrokes
  // must not be replayed. Byte cursors count the UTF-8 output on the wire.
  const transports = [];
  const input = [];
  const output = Buffer.from("größer\r\n");
  let terminalClosed = false;
  await page.routeWebSocket("**/terminal/**", (socket) => {
    const target = new URL(socket.url());
    expect(target.pathname).toBe("/terminal/" + group.id);
    expect(target.searchParams.get("agent")).toBe(saved.id);
    expect(target.searchParams.get("cursor")).toBe(
      String(transports.length ? output.length : 0),
    );
    const session = target.searchParams.get("session");
    if (transports.length) expect(session).toBe(transports[0]);
    transports.push(session);
    socket.onMessage((raw) => {
      const frame = JSON.parse(String(raw));
      if (frame.type === "close") terminalClosed = true;
      if (frame.type === "ping") socket.send(JSON.stringify({ type: "pong" }));
      if (frame.type === "input") {
        const data = Buffer.from(frame.data, "base64").toString();
        input.push([data, frame.sequence]);
        if (data === "z" && transports.length === 1) {
          socket.close();
          return;
        }
      }
      if (frame.sequence)
        socket.send(JSON.stringify({ type: "ack", sequence: frame.sequence }));
    });
    socket.send(JSON.stringify({ type: "status", status: "ready" }));
    if (transports.length === 1) socket.send(output);
  });
  await draft.fill("/terminal");
  await draft.press("Enter");
  const terminal = page.getByRole("dialog", { name: "VM-Terminal" });
  await expect(terminal.locator("output")).toHaveText("Verbunden");
  await expect(terminal.getByRole("group")).toContainText("größer");
  await page.keyboard.type("az");
  await expect.poll(() => input.map((item) => item[0]).join("")).toBe("azz");
  expect(input[1]).toEqual(input[2]);
  expect(transports).toHaveLength(2);
  await terminal.getByRole("button", { name: "Schließen" }).click();
  await expect.poll(() => terminalClosed).toBe(true);
  // A changed Git host key needs explicit approval before a retry.
  const challenge = {
    host: "gitea.example.test:2222",
    fingerprint: "SHA256:new-fingerprint",
    publicKey: "ecdsa-sha2-nistp256 new-public-key",
    repositorySourceId: "git-root",
    previousFingerprint: "SHA256:previous-fingerprint",
  };
  let attempts = 0;
  let confirmed = false;
  let editorStopped = false;
  await page.context().route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    const send = (data) => route.fulfill({ json: { data } });
    if (query.includes("editorSession(") && confirmed) {
      expect(variables).toEqual({ id: group.id, agent: saved.id });
      return send({
        editorSession: { id: "ready", machineName: "test", sandbox: "microvm" },
      });
    }
    if (query.includes("stopEditor(")) {
      expect(variables).toEqual({ id: group.id, session: "ready" });
      editorStopped = true;
      return send({ stopEditor: true });
    }
    if (query.includes("startEditor(")) {
      expect(query).toContain("repositorySourceId previousFingerprint");
      expect(variables).toEqual({ id: group.id, agent: saved.id });
      attempts++;
      return send({
        startEditor: confirmed
          ? {
              session: {
                id: "ready",
                url: "/ide/" + group.id + "/ready/?folder=%2Fsrc",
              },
              hostKey: {},
              error: "",
            }
          : {
              session: {},
              hostKey: challenge,
              error: "host key needs confirmation",
            },
      });
    }
    if (query.includes("trustRepositoryHostKey(")) {
      expect(variables).toEqual({
        sourceId: challenge.repositorySourceId,
        host: challenge.host,
        publicKey: challenge.publicKey,
        previousFingerprint: challenge.previousFingerprint,
      });
      confirmed = true;
      return send({ trustRepositoryHostKey: true });
    }
    return route.continue();
  });
  await page.context().route("**/ide/" + group.id + "/ready/**", (route) =>
    route.fulfill({
      contentType: "text/html",
      body: "<h1>Editor ready</h1>",
    }),
  );
  await draft.fill("/editor");
  await draft.press("Enter");
  const opens = page.context().waitForEvent("page");
  await page.getByRole("link", { name: /VS Code in neuem Tab/ }).click();
  const editorTab = await opens;
  await expect(
    editorTab.getByText("Git-Host-Schlüssel prüfen", { exact: true }),
  ).toBeVisible();
  for (const value of [
    challenge.host,
    challenge.fingerprint,
    challenge.previousFingerprint,
  ]) {
    await expect(editorTab.getByText(value, { exact: true })).toBeVisible();
  }
  expect(attempts).toBe(1);
  expect(confirmed).toBe(false);
  await editorTab
    .getByRole("button", { name: "Schlüssel vertrauen und erneut verbinden" })
    .click();
  await expect(
    editorTab.getByRole("heading", { name: "Editor ready" }),
  ).toBeVisible();
  expect(attempts).toBe(2);
  expect(new URL(editorTab.url()).searchParams.get("folder")).toBe("/src");
  await editorTab.close();
  await page.keyboard.press("Escape");
  const sessionMenu = async () => {
    await draft.fill("/editor");
    await draft.press("Enter");
    await expect(page.getByRole("dialog")).toContainText("microvm");
  };
  await sessionMenu();
  await heading("Webapp-Vorschau");
  const portInput = page.locator("[name=port]");
  await portInput.fill("9842");
  await apply.click();
  await expect(page.locator("#panel").getByRole("alert")).toContainText("9842");
  await portInput.fill("8050");
  await apply.click();
  await expect(
    page.getByRole("link", { name: /Vorschau öffnen/ }),
  ).toHaveAttribute("href", "/preview/" + group.id + "/ready/8050/");
  await page.keyboard.press("Escape");
  await sessionMenu();
  await page
    .locator("[name=selection]")
    .selectOption({ label: "Editor beenden" });
  await heading("Editor beenden?");
  expect(editorStopped).toBe(false);
  await submitDialog();
  expect(editorStopped).toBe(true);
  expect(errors).toEqual([]);
} finally {
  await browser.close();
}
