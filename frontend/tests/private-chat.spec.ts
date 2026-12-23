import { expect, test } from "@playwright/test";
import { installPushFixture } from "./fixtures/push-fixture";
import { adminStatus, config } from "./fixtures/visual-data";

test("private messages avoid drafts and expire after user inactivity", async ({
  page,
}) => {
  await page.clock.install();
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
    name: "Privater Kurzchat",
    exact: true,
  });
  await open.click();
  const input = page.getByRole("textbox", { name: "Private Nachricht" });
  await expect(input).toBeEnabled();
  await expect(page.locator("[data-short-chat-draft]")).toHaveCount(0);
  await input.fill("secret marker");
  await input.press("Enter");
  await expect(page.getByText("secret reply")).toBeVisible();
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
  await expect(input).toHaveValue("");
  await expect(page.getByText("secret reply")).toHaveCount(0);
  await page.getByRole("button", { name: "Jetzt löschen" }).click();
  await expect(open).toBeVisible();
});
