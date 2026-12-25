import { expect, test, type Page } from "@playwright/test";
import { installPushFixture } from "./fixtures/push-fixture";
import { adminStatus, config } from "./fixtures/visual-data";

async function ordinaryChatFixture(page: Page) {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  function resolve(query: string) {
    if (query.includes("status{")) return { status: adminStatus };
    if (query.includes("shortChatModelOptions"))
      return {
        shortChatModelOptions: {
          presets: [],
          defaults: { main: { providerId: "a", modelId: "normal" } },
        },
        modelProviders: [],
      };
    return config;
  }
  await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    await route.fulfill({
      json: { data: resolve(route.request().postDataJSON().query) },
    });
  });
}

test("private messages avoid drafts and expire after user inactivity", async ({
  page,
}) => {
  await page.clock.install();
  await ordinaryChatFixture(page);
  await page.routeWebSocket("**/private-chat", (socket) => {
    socket.onMessage((data) => {
      if (JSON.parse(String(data)).type === "question")
        socket.send(JSON.stringify({ type: "done", text: "secret reply" }));
    });
    socket.send(
      JSON.stringify({
        type: "ready",
        model: "private-model",
        search: "tinfoil",
        vm: true,
      }),
    );
  });
  await page.goto("/#/chats");
  const open = page.getByRole("button", {
    name: "Privater Chat",
    exact: true,
  });
  await open.click();
  const input = page.getByRole("textbox", { name: "Private Nachricht" });
  await expect(input).toBeEnabled();
  await expect(page.locator("[data-short-chat-draft]")).toHaveCount(0);
  await input.fill("secret marker");
  await input.press("Enter");
  await expect(page.getByText("secret reply")).toBeVisible();
  await input.press("ArrowUp");
  await expect(input).toHaveValue("secret marker");
  await input.press("ArrowDown");
  await expect(input).toHaveValue("");
  await page.clock.fastForward(29 * 60000);
  await input.fill("secret draft");
  await page.clock.fastForward(2 * 60000);
  await expect(input).toHaveValue("secret draft");
  await page.clock.fastForward(28 * 60000 + 1000);
  await expect(open).toBeVisible();
  expect(
    await page.evaluate(() => JSON.stringify([localStorage, sessionStorage])),
  ).not.toContain("secret");
  await open.click();
  await input.press("ArrowUp");
  await expect(input).toHaveValue("");
  await expect(page.getByText("secret reply")).toHaveCount(0);
  await page.getByRole("button", { name: "Jetzt löschen" }).click();
  await expect(open).toBeVisible();
});

for (const width of [390, 1280]) {
  test(`private chat uses the regular composer and steers without storing tool activity (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 820 });
    await ordinaryChatFixture(page);
    const outbound: string[] = [];
    const requests: string[] = [];
    page.on("request", (r) => requests.push(r.url() + " " + r.postData()));
    await page.addInitScript(() => {
      const put = IDBObjectStore.prototype.put;
      IDBObjectStore.prototype.put = function (...args) {
        const raw = JSON.stringify(args, (_, x) =>
          x instanceof File ? x.name : x,
        );
        if (raw.includes("private-test"))
          throw new Error("private content in indexedDB");
        return put.apply(this, args);
      };
    });
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await page.routeWebSocket("**/private-chat", (socket) => {
      const reply = (fields: object) => socket.send(JSON.stringify(fields));
      const activity = {
        name: "run_code",
        arguments: JSON.stringify({ command: "echo private-test" }),
        network: false,
        justification: "",
      };
      socket.onMessage((raw) => {
        const item = JSON.parse(String(raw));
        if (item.type === "activity") return;
        outbound.push(item.type);
        if (item.type === "question") {
          reply({ type: "accepted", id: item.id });
          reply({ type: "delta", id: "a", text: "Zwischenstand" });
          reply({ type: "message", id: "a", text: "Zwischenstand" });
          reply({ type: "delta", id: "lost", text: "Verworfener Entwurf" });
          reply({
            type: "tool",
            id: "t",
            activity: { ...activity, content: '{"status":"running"}' },
          });
          reply({ type: "retry" });
          reply({
            type: "preview",
            id: "a",
            text: "[private-test-Live](https://example.test/unconfirmed)",
          });
        } else if (item.type === "steer") {
          reply({ type: "discard", id: "a" });
          reply({ type: "resuming" });
          expect(item.text).toBe("private-test\nÄnderung");
          expect(item.file?.name).toBe("private-test.txt");
          reply({ type: "accepted", id: item.id });
          reply({
            type: "tool",
            id: "t",
            activity: {
              ...activity,
              content:
                '{"result":{"output":"private-test-result","status":"completed"}}',
            },
          });
          reply({ type: "delta", id: "b", text: "Letzte" });
          reply({ type: "message", id: "b", text: "Letzte Antwort" });
          reply({ type: "done", text: "Letzte Antwort" });
        } else if (item.type === "cancel") {
          reply({ type: "delta", id: "b", text: "private-test-unverified" });
          reply({ type: "error" });
        }
      });
      reply({ type: "ready", model: "private-model", search: "off", vm: true });
    });
    await page.goto("/#/chats");
    const composer = page.locator("[data-chat-composer] textarea");
    await expect(composer).toBeVisible();
    const before = (await composer.boundingBox())!;
    const open = page.getByRole("button", {
      name: "Privater Chat",
      exact: true,
    });
    await open.click();
    const input = page.getByRole("textbox", { name: "Private Nachricht" });
    await expect(input).toBeEnabled();
    await expect(page.locator("[data-chat-header]")).toHaveCount(1);
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(input).toHaveAttribute("autocomplete", "off");
    await expect(input).toHaveAttribute("spellcheck", "false");
    const after = (await input.boundingBox())!;
    expect(after.width).toBeCloseTo(before.width, 0);
    expect(after.height).toBeCloseTo(before.height, 0);
    await input.fill("private-test start");
    await input.press("Enter");
    await expect(page.getByText("Zwischenstand", { exact: true })).toHaveCount(
      1,
    );
    await expect(page.getByText(/Unterbrochen, neuer Versuch/)).toBeVisible();
    await expect(page.getByText("Verworfener Entwurf")).toHaveCount(0);
    await expect(page.getByText("private-test-Live")).toBeVisible();
    await expect(
      page.getByRole("link", { name: "private-test-Live" }),
    ).toHaveCount(0);
    const call = page.getByRole("button", { name: /Befehl ausführen/ });
    await expect(call).toContainText("Arbeitet");
    await expect(input).toBeEditable();
    await input.fill("private-test");
    await input.press("Shift+Enter");
    await input.pressSequentially("Änderung");
    await page.locator("[data-chat-composer] input[type=file]").setInputFiles({
      name: "private-test.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("private-test"),
    });
    await page.getByRole("button", { name: "Nachricht senden" }).click();
    await expect(page.getByText("Letzte Antwort", { exact: true })).toHaveCount(
      1,
    );
    await expect(page.locator('[data-slot="user-message-bubble"]')).toHaveCount(
      2,
    );
    await expect(page.getByText("private-test-Live")).toHaveCount(0);
    await expect(page.getByText("Zwischenstand", { exact: true })).toHaveCount(
      1,
    );
    await expect(call).toHaveCount(1);
    await expect(call).toContainText("Abgeschlossen");
    await call.click();
    await expect(
      page.getByText("private-test-result", { exact: true }),
    ).toBeVisible();
    expect(outbound).toEqual(["question", "steer"]);
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
    ).toBeLessThanOrEqual(width);
    await input.fill("private-test cancel");
    await input.press("Enter");
    await page.getByRole("button", { name: "Stoppen" }).click();
    await expect(input).toBeEditable();
    await expect(page.getByRole("alert")).toBeVisible();
    await expect(page.getByText("private-test-unverified")).toHaveCount(0);
    await expect(page.getByText("Letzte Antwort", { exact: true })).toHaveCount(
      1,
    );
    expect(outbound).toEqual(["question", "steer", "question", "cancel"]);
    await page.getByRole("button", { name: "Jetzt löschen" }).click();
    await expect(open).toBeVisible();
    await expect(page.getByText("private-test-result")).toHaveCount(0);
    expect(
      await page.evaluate(() => JSON.stringify([localStorage, sessionStorage])),
    ).not.toContain("private-test");
    expect(requests.join(" ")).not.toContain("private-test");
    expect(requests.filter((r) => r.includes("/attachments/"))).toHaveLength(0);
    expect(errors).toEqual([]);
  });
}

test("a private chat closes on new conversation and on disconnect, including an unsent draft", async ({
  page,
}) => {
  await ordinaryChatFixture(page);
  let disconnect: () => void = () => {
    throw new Error("socket missing");
  };
  let closed = 0;
  await page.routeWebSocket("**/private-chat", (socket) => {
    const reply = (fields: object) => socket.send(JSON.stringify(fields));
    disconnect = () => {
      void socket.close();
    };
    socket.onClose(() => closed++);
    socket.onMessage((raw) => {
      const item = JSON.parse(String(raw));
      if (item.type === "question") {
        if (item.text === "invalid") {
          reply({ type: "rejected", id: item.id });
          return;
        }
        reply({ type: "accepted", id: item.id });
        reply({ type: "message", id: "a", text: "private-test answer" });
      } else if (item.type === "steer") {
        reply({ type: "done", text: "private-test answer", more: true });
        reply({ type: "accepted", id: item.id });
        reply({ type: "message", id: "b", text: "next turn" });
        reply({ type: "done", text: "next turn" });
      }
    });
    reply({ type: "ready", model: "m", search: "off", vm: false });
  });
  await page.goto("/#/chats");
  const open = page.getByRole("button", {
    name: "Privater Chat",
    exact: true,
  });
  const input = page.getByRole("textbox", { name: "Private Nachricht" });
  await open.click();
  await input.fill("invalid");
  await input.press("Enter");
  await expect(page.getByRole("alert")).toBeVisible();
  await expect(page.getByRole("button", { name: "Stoppen" })).toHaveCount(0);
  await input.fill("first");
  await input.press("Enter");
  const answer = page.getByText("private-test answer", { exact: true });
  await expect(answer).toBeVisible();
  await input.fill("second");
  await input.press("Enter");
  await expect(page.getByText("next turn", { exact: true })).toBeVisible();
  await expect(answer).toHaveCount(1);
  await input.fill("private-test draft");
  await page
    .getByRole("link", { name: "Neue Unterhaltung", exact: true })
    .click();
  await expect(open).toBeVisible();
  await expect.poll(() => closed).toBe(1);
  await expect(page.locator("[data-short-chat-draft] textarea")).toBeFocused();
  await open.click();
  await input.press("ArrowUp");
  await expect(input).toHaveValue("");
  await expect(answer).toHaveCount(0);
  await input.fill("private-test draft two");
  disconnect();
  await expect(open).toBeVisible();
  await open.click();
  await input.press("ArrowUp");
  await expect(input).toHaveValue("");
});
