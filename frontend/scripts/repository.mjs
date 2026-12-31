import { chooseCommand } from "./command-palette.mjs";
// Exercise the UI using the SSH worker fixture.
import { chromium, expect } from "@playwright/test";

const [baseURL, chat] = process.argv.slice(2);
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
    await expect(page.locator("#command-selection")).toHaveText(
      new RegExp(`^${value}, `),
    );
    await draft.press("Enter");
  };
  await command("/machine");
  const target = page.getByRole("combobox", { name: "Maschine oder Pool" });
  const active = page.locator('#panel [role="option"][aria-selected="true"]');
  await expect(target).toBeFocused();
  await expect(active).toHaveText("Pool, Pool");
  await target.fill("Worker");
  await target.press("Enter");
  await command("/machine");
  await expect(target).toBeFocused();
  await expect(active).toHaveText("Worker, Maschine");
  await target.fill("Pool");
  await target.press("Enter");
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
    "Terminal beendet, Exit-Code 7",
  );
  await shell.getByRole("button", { name: "Neue Shell starten" }).click();
  await expect(shell.locator("output")).toHaveText("Verbunden", {
    timeout: 15000,
  });
  await shell.getByRole("button", { name: "Schließen" }).click();
  await expect(shell).toBeHidden();

  const api = async (query, variables) =>
    (
      await ctx.request.post("/api", {
        headers: { Origin: baseURL },
        data: { query, variables },
      })
    ).json();
  await Promise.all([
    page.waitForResponse(
      (response) => response.request().postDataJSON()?.query === "machines",
    ),
    page.goto("/#/settings/personal/machines/pools"),
  ]);
  await page.evaluate(
    () =>
      new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(resolve)),
      ),
  );
  // The pool row actions are rendered on the GPUI canvas.
  await page.mouse.click(1111, 232);
  const pool = page.locator("#panel");
  await expect(pool.locator(".connection-row")).toHaveCount(2);
  const worker = pool.locator(".connection-row").filter({ hasText: "Worker" });
  const spare = pool.locator(".connection-row").filter({ hasText: "Spare" });
  await expect(worker).toContainText("Wird geprüft");
  await expect(spare).toContainText("Ausstehend");
  await page.screenshot({ path: "/tmp/zentrale-pool-probe.png" });
  await expect(worker).toContainText("Bereit", { timeout: 10000 });
  await expect(spare).toContainText("Keine SSH-Verbindung", { timeout: 10000 });
  await expect(pool.locator("#controls [role=status]")).toHaveText(
    "Verbindungstest abgeschlossen.",
  );
  await page.keyboard.press("Escape");
  await expect(pool).toBeHidden();
  await page.mouse.click(1075, 232);
  const monaco = page.locator(".pool-config-editor .monaco-editor");
  await expect(monaco).toBeVisible({ timeout: 20000 });
  await page.screenshot({ path: "/tmp/zentrale-pool-editor.png" });
  const poolDocument = pool.locator('textarea[name="yaml"]');
  await expect(
    pool.getByRole("button", { name: "Post-Quantum kopieren" }),
  ).toBeVisible();
  await expect(
    pool.getByRole("button", { name: "Kompatiblen Schlüssel kopieren" }),
  ).toBeVisible();
  await expect(poolDocument).toHaveValue(/member_ids:[\s\S]*worker/);
  await monaco.locator(".view-lines").click();
  await page.keyboard.press("Control+Home");
  await page.keyboard.insertText("# Browser fixture\n");
  await expect(poolDocument).toHaveValue(/^# Browser fixture/);
  await pool.getByRole("button", { name: "Speichern", exact: true }).click();
  await expect(pool).toBeHidden();
  expect(
    (await api("poolConfiguration", { id: "pool" })).poolConfiguration.yaml,
  ).toMatch(/^# Browser fixture/);
  // Both pages share the same inventory.
  await page.goto("/#/settings/personal/machines/hosts");
  await page.evaluate(
    () =>
      new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(resolve)),
      ),
  );
  await page.mouse.click(400, 186);
  await expect(monaco).toBeVisible();
  await expect(poolDocument).toHaveValue(/known_hosts:/);
  await expect(poolDocument).toHaveValue(/jumps:/);
  await expect(
    pool.getByRole("button", { name: "Post-Quantum kopieren" }),
  ).toHaveCount(3);
  await page.keyboard.press("Escape");
  await expect(pool).toBeHidden();
  await page.goto("/#/chats/" + chat);
  expect((await ctx.request.get("/ide/" + chat + "/invalid/")).status()).toBe(
    404,
  );
  await command("/attach-repo");
  const picker = page.locator("#panel");
  await expect(picker).toHaveAttribute("data-native-body", "");
  const search = picker.locator('input[role="combobox"]');
  await expect(search).toHaveAttribute("data-gpui-focused", "");
  await page.keyboard.insertText("fixture");
  await expect(search).toHaveValue("fixture");
  await expect(page.locator("#feedback")).toContainText(
    "Kein verbundenes Konto.",
  );
  const address = "git@example.org:group/fixture.git";
  await page.keyboard.press("Control+a");
  await page.keyboard.insertText(address);
  await expect(active).toHaveText(address);
  await page.keyboard.press("Enter");
  await expect(picker.getByText(address, { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  const history = (await api("conversation", { id: chat })).conversation
    .messages;
  expect(
    history.some(
      (message) =>
        message.role === "tool" &&
        message.activities?.some(
          (activity) =>
            activity.name === "run_shell" &&
            activity.arguments.includes("git clone"),
        ),
    ),
  ).toBe(true);
  await chooseCommand(page, "Arbeitsverzeichnisse");
  await expect(page.locator("#heading")).toHaveText("Worker (127.0.0.1)");
  await page.getByRole("button", { name: /64.0 KiB/ }).click();
  await expect(
    page.getByRole("button", { name: "Arbeitsverzeichnis leeren" }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  const before = (await api("sidebar", {})).chats.map((row) => row.id);
  await command("/new");
  await expect(page).toHaveURL(/\/#\/chats$/);
  await expect(page.locator("#draft")).not.toHaveAttribute(
    "data-conversation",
    /.+/,
  );
  await expect(page.locator("#panel")).toBeHidden();
  expect((await api("sidebar", {})).chats.map((row) => row.id)).toEqual(before);
  const created = (await api("createConversation", { target: "pool:pool" }))
    .createConversation.id;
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
