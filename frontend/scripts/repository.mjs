// Called from the SSH fixture once Goose has prepared a real Git proposal.
import { chromium, expect } from "@playwright/test";

const [baseURL, chat, branch] = process.argv.slice(2);
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM_PATH,
  args: [
    "--enable-unsafe-swiftshader",
    "--use-angle=swiftshader",
    "--disable-webgpu",
  ],
});
try {
  const ctx = await browser.newContext({
    baseURL,
    viewport: { width: 1207, height: 712 },
  });
  const result = await ctx.request.post("/api", {
    headers: { Origin: baseURL },
    data: {
      query: "login",
      variables: { username: "admin", password: "ci-only-test-password" },
    },
  });
  expect(result.ok()).toBe(true);
  const page = await ctx.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("/#/chats/" + chat);
  const draft = page.locator("#draft");
  const command = async (value) => {
    await expect(page.locator("#panel")).toBeHidden();
    await draft.fill(value);
    await draft.press("Enter");
  };
  await command("/machine");
  const target = page.locator('[name="target"]');
  await expect(target.locator("option:checked")).toHaveText("Pool · Pool");
  await target.selectOption({ label: "Worker · Maschine" });
  await page.locator("#apply").click();
  await command("/machine");
  await expect(target.locator("option:checked")).toHaveText(
    "Worker · Maschine",
  );
  await target.selectOption({ label: "Pool · Pool" });
  await page.locator("#apply").click();
  await expect(target).toBeHidden();
  const terminal = "/terminal/chat/" + chat;
  const rejected = await ctx.request.post(terminal, {
    headers: { Origin: "https://invalid.example" },
  });
  expect(rejected.status()).toBe(403);
  const accepted = await ctx.request.post(terminal, {
    headers: { Origin: baseURL },
  });
  expect(await accepted.json()).toEqual({ status: "ok" });
  const resultFromPty = await page.evaluate(async (path) => {
    const url = new URL(path + "?cols=95&rows=35", location.href);
    url.protocol = "ws:";
    return await new Promise((resolve, reject) => {
      const ws = new WebSocket(url);
      ws.binaryType = "arraybuffer";
      let output = "";
      let ack = 0;
      const timer = setTimeout(() => {
        ws.close();
        reject(new Error("PTY timeout"));
      }, 10000);
      ws.onerror = reject;
      ws.onopen = () => ws.send(JSON.stringify({ type: "ping" }));
      ws.onmessage = ({ data }) => {
        if (typeof data !== "string") {
          output += new TextDecoder().decode(data);
          return;
        }
        const frame = JSON.parse(data);
        if (frame.status === "ready") {
          ws.send(
            JSON.stringify({
              type: "resize",
              cols: 115,
              rows: 48,
              sequence: 1,
            }),
          );
          ws.send(
            JSON.stringify({
              type: "input",
              encoding: "base64",
              data: btoa("stty size; exit 0\n"),
              sequence: 2,
            }),
          );
        }
        if (frame.type === "ack") ack = frame.sequence;
        if (frame.type === "error" || frame.type === "exit") {
          clearTimeout(timer);
          ws.close();
          if (frame.type === "error") reject(new Error(frame.message));
          else resolve({ output, ack, exit: frame.code });
        }
      };
    });
  }, terminal);
  expect(resultFromPty.output).toContain("48 115");
  expect(resultFromPty.ack).toBe(2);
  expect(resultFromPty.exit).toBe(0);
  await command("/terminal");
  const shell = page.locator("#terminal");
  await expect(shell.locator("output")).toHaveText("Verbunden", {
    timeout: 15000,
  });
  await expect(shell.locator("textarea")).toBeFocused();
  await page.keyboard.type("exit 7");
  await page.keyboard.press("Enter");
  await expect(shell.locator("output")).toHaveText(
    "Terminal beendet · Exit-Code 7",
  );
  await shell.getByRole("button", { name: "Neue Shell starten" }).click();
  await expect(shell.locator("output")).toHaveText("Verbunden", {
    timeout: 15000,
  });
  await shell.getByRole("button", { name: "Schließen" }).click();
  await expect(shell).toBeHidden();

  await command("/editor");
  await expect(
    page.getByRole("link", { name: "VS Code in neuem Tab öffnen" }),
  ).toHaveAttribute("href", "/#/editor/" + chat);
  await page.keyboard.press("Escape");
  const api = async (query, variables) =>
    (
      await ctx.request.post("/api", {
        headers: { Origin: baseURL },
        data: { query, variables },
      })
    ).json();
  const started = (await api("startEditor", { id: chat })).startEditor.session;
  const version = started.url + "version";
  const guest = await browser.newContext({ baseURL });
  expect((await guest.request.get(version)).status()).toBe(401);
  await guest.close();
  await expect
    .poll(async () => (await ctx.request.get(version)).text())
    .toBe("editor transport fixture");
  expect(
    (await api("stopEditor", { id: chat, session: started.id })).stopEditor,
  ).toBe(true);
  await expect
    .poll(async () => (await ctx.request.get(version)).ok())
    .toBe(false);
  await command("/repo");
  const operation = page.locator('[name="query.operation"]');
  const search = page.locator('[name="query.query"]');
  await expect(operation).toBeVisible();
  await expect(search).toBeHidden();
  await operation.selectOption({ label: "Nach Text suchen" });
  await expect(search).toBeVisible();
  await operation.selectOption({ label: "Datei lesen" });
  await expect(search).toBeHidden();
  await page.locator('[name="query.path"]').fill("README.md");
  await page.locator("#apply").click();
  await expect(page.locator("pre.preview")).toHaveText(
    "only committed contents\n",
    { timeout: 15000 },
  );
  await page.keyboard.press("Escape");

  await command("/activity");
  await expect(page.locator(".preview.activity")).toContainText("Git-Quelle");
  await page.keyboard.press("Escape");

  await command("/diff");
  const review = page.locator(".git-review");
  await expect(review).toContainText(branch);
  await expect(review.locator(".added")).toContainText("proposed change");
  await expect(review.locator(".removed")).toContainText(
    "only committed contents",
  );
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.locator("#dismiss")).toBeVisible();
  expect(
    await page
      .locator("#panel")
      .evaluate((p) => p.scrollWidth <= p.clientWidth),
  ).toBe(true);
  await review.locator("summary").click();
  await expect(review.locator("pre.patch")).toContainText("+proposed change");
  await page.locator('[name="message"]').fill("Reviewed");
  await page.locator("#apply").click();
  await expect(page.locator("#heading")).toHaveText("Push abgeschlossen.", {
    timeout: 15000,
  });
  await page.keyboard.press("Escape");
  await command("/new");
  await expect(
    target.locator("option", { hasText: "Pool · Pool" }),
  ).toHaveCount(1);
  await target.selectOption({ label: "Pool · Pool" });
  await page.getByRole("button", { name: "Unterhaltung starten" }).click();
  await expect.poll(() => page.url().split("/").at(-1)).not.toBe(chat);
  const created = page.url().split("/").at(-1);
  expect((await api("placement", { id: created })).agent.preferredTarget).toBe(
    "pool:pool",
  );
  expect(
    (await api("setConversationTarget", { id: created, target: "" }))
      .setConversationTarget,
  ).toBeTruthy();
  expect(errors).toEqual([]);
} finally {
  await browser.close();
}
