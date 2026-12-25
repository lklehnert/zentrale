import { expect, test } from "@playwright/test";
import { chatActions, openChatContext } from "./fixtures/chat-actions";
import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";
import { installPushFixture } from "./fixtures/push-fixture";
import { adminStatus, agent, config } from "./fixtures/visual-data";

const alpha = {
  providerId: "a",
  modelId: "alpha-code",
  displayName: "Alpha",
  providerName: "Provider A",
  reasoningLevel: "low",
  contextWindow: 80000,
};
const betaA = {
  ...alpha,
  modelId: "beta-a-code",
  displayName: "Beta",
  reasoningLevel: "high",
  contextWindow: 160000,
};
const betaB = {
  ...betaA,
  modelId: "beta-b-code",
  providerId: "b",
  providerName: "Provider B",
};
const presets = [alpha, betaA, betaB];
const privateModel = {
  id: "private-code",
  providerId: "private-provider",
  name: "Private Code",
  contextWindow: 262144,
  reasoningLevels: [],
};
const privateProvider = {
  id: privateModel.providerId,
  name: "Private",
  personal: true,
};

test("a private model shows its catalog context limit in the chat draft", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  function resolve(query: string) {
    if (query.includes("status{")) return { status: adminStatus };
    if (query.includes("shortChatModelOptions")) {
      return {
        shortChatModelOptions: { presets, defaults: { main: alpha } },
        modelProviders: [privateProvider],
      };
    }
    if (query.includes("models(providerId:")) return { models: [privateModel] };
    if (query.includes("model(providerId:")) return { model: privateModel };
    return config;
  }
  await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    const { query } = route.request().postDataJSON();
    await route.fulfill({ json: { data: resolve(query) } });
  });

  await page.goto("/#/chats");
  await expect(
    page.getByRole("button", { name: "Persönliches Modell", exact: true }),
  ).toHaveCount(0);
  await page
    .getByRole("button", { name: "Unterhaltungsaktionen", exact: true })
    .click();
  await page
    .getByRole("menuitem", { name: "Persönliches Modell", exact: true })
    .click();
  const chooser = page.getByRole("dialog", { name: "Persönliches Modell" });
  await chooser.getByRole("listbox").selectOption({ index: 0 });
  await expect(
    chooser.getByRole("option", { name: /Private Code/ }),
  ).toHaveCount(1);
  await chooser.getByRole("button", { name: "Weiter" }).click();
  await chooser.getByRole("button", { name: "Auswahl übernehmen" }).click();
  await openChatContext(page, false);
  await expect(
    page.getByRole("dialog", { name: "Kontextfenster" }),
  ).toContainText("262.144");
});

test("chat model popover uses catalog names and disambiguates by provider", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  let active = alpha;
  let running = true;
  const chat = {
    ...agent,
    id: "chat-model-fixture",
    projectId: "",
    name: "Chat",
  };
  const mutationChoices: unknown[] = [];
  const stoppedAgents: string[] = [];

  function resolve(query: string) {
    if (query.includes("status{")) return { status: adminStatus };
    if (query.includes("shortChatModelOptions"))
      return { shortChatModelOptions: { presets, defaults: { main: alpha } } };
    if (query.includes("conversationModels("))
      return {
        conversationModels: { main: active },
        conversationModelPresets: presets,
        modelProviders: [privateProvider],
      };
    if (query.includes("models(providerId:")) return { models: [privateModel] };
    if (query.includes("shortChat(")) return { shortChat: chat };
    if (isTranscriptQuery(query))
      return bootstrapData(
        query,
        {
          agent: {
            ...chat,
            status: running ? "running" : "stopped",
            contextWindow: active.contextWindow,
            contextTokens: 20000,
          },
          messages: [],
          jobs: [],
          questions: [],
        },
        { agents: [] },
      );
    return config;
  }

  const fixture = await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();

    if (query.includes("setConversationModel(")) {
      mutationChoices.push(variables.choice);
      active = betaA;
      await route.fulfill({ json: { data: { setConversationModel: true } } });
      await fixture.push();
    } else if (query.includes("stopAgent(")) {
      stoppedAgents.push(variables.agentId);
      running = false;
      await route.fulfill({ json: { data: { stopAgent: true } } });
      await fixture.push();
    } else await route.fulfill({ json: { data: resolve(query) } });
  });

  await page.goto("/#/chats");
  const model = page
    .getByRole("button", { name: "Modell", exact: false })
    .filter({ has: page.locator('[data-slot="select-value"]') });
  await expect(model).toHaveText("Alpha · low");
  await model.focus();
  await page.keyboard.press("Space");
  const options = page.getByRole("listbox");
  await expect(options.getByRole("option")).toHaveText([
    "Alpha · low",
    "Beta · Provider A · high",
    "Beta · Provider B · high",
  ]);
  await options
    .getByRole("option", { name: "Beta · Provider B · high" })
    .click();
  await expect(model).toHaveText("Beta · Provider B · high");
  await expect(options).not.toBeVisible();
  expect(mutationChoices).toEqual([]);
  await openChatContext(page, false);
  const contextPanel = page.getByRole("dialog", { name: "Kontextfenster" });
  await expect(contextPanel).toContainText("160.000");
  await expect(
    contextPanel.getByRole("button", { name: /compact|verdichten/i }),
  ).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(chatActions(page, false)).toBeFocused();

  await page.goto(`/#/chats/${chat.id}`);
  const stop = page.getByRole("button", { name: "Stoppen", exact: true });
  await expect(stop).toBeVisible();
  await openChatContext(page, false);
  await expect(contextPanel).toContainText(/25\s*%/);
  await page.keyboard.press("Escape");
  await chatActions(page, false).click();
  await page
    .getByRole("menuitem", { name: "Modelle ändern", exact: true })
    .click();
  const dialog = page.getByRole("dialog", { name: "Modelle der Unterhaltung" });
  const activeModel = dialog.getByRole("group", { name: "Aktives Modell" });
  await expect(activeModel).toContainText("Alpha");
  const search = dialog.getByRole("textbox", { name: "Modelle suchen" });
  await search.fill("Provider A");
  const matches = dialog.getByRole("listbox", { name: "Modell oder Katalog" });
  await expect(matches.getByRole("option")).toHaveCount(2);
  await search.fill("beta-a-code");
  await expect(matches.getByRole("option")).toHaveCount(1);
  await search.press("ArrowDown");
  expect(mutationChoices).toEqual([]);
  await page.keyboard.press("Enter");
  await expect(page.locator("#panel select option:checked")).toHaveText("high");
  expect(mutationChoices).toEqual([]);
  await page.getByRole("button", { name: "Übernehmen" }).click();
  await expect(activeModel).toContainText("Beta");
  await expect(activeModel).toContainText("Provider A");
  expect(mutationChoices).toEqual([
    { providerId: "a", modelId: "beta-a-code", reasoningLevel: "high" },
  ]);

  await expect(
    dialog.getByRole("button", { name: "Codex-Prüfmodell" }),
  ).toBeVisible();
  await search.fill("Persönlich");
  await expect(matches.getByRole("option")).toHaveCount(1);
  await dialog.getByRole("button", { name: "Weiter" }).click();
  const catalog = page.getByRole("dialog", { name: "Modellkatalog" });
  await expect(
    catalog.getByRole("option", { name: /Private Code/ }),
  ).toBeAttached();
  await page.keyboard.press("Escape");
  await expect(catalog).not.toBeVisible();
  expect(mutationChoices).toHaveLength(1);

  await stop.click();
  await expect.poll(() => stoppedAgents).toEqual([chat.id]);
  await expect(stop).toHaveCount(0);
});

test("connection toast uses the top right and aligns icon and close button at the top", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await installPushFixture(page, (query) =>
    query.includes("status{") ? { status: adminStatus } : config,
  );
  await page.route("**/graphql", async (route) => {
    const { query } = route.request().postDataJSON();
    await route.fulfill({
      json: {
        data: query.includes("status{") ? { status: adminStatus } : config,
      },
    });
  });
  await page.goto("/#/chats");
  await expect(
    page.getByRole("heading", { name: "Neue Unterhaltung" }),
  ).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));

  const toast = page
    .locator('[data-slot="toast"]')
    .filter({ hasText: "Verbindung unterbrochen" });
  await expect(toast).toBeVisible();
  const box = (await toast.boundingBox())!;
  expect(box.y).toBeLessThan(50);
  expect(box.x + box.width).toBeGreaterThan(1230);
  expect(box.width).toBeCloseTo(540, 0);
  const positions = await toast.evaluate((card) => {
    const bounds = (slot: string) =>
      card.querySelector(`[data-slot="${slot}"]`)!.getBoundingClientRect();
    const icon = bounds("toast-indicator");
    const close = bounds("toast-close");
    const content = bounds("toast-content");

    return {
      icon: { x: icon.x, y: icon.y },
      close: { x: close.x, y: close.y },
      content: { x: content.x, y: content.y },
    };
  });

  expect(Math.abs(positions.icon.y - positions.content.y)).toBeLessThan(4);
  expect(Math.abs(positions.close.y - positions.content.y)).toBeLessThan(4);
  expect(positions.icon.x).toBeLessThan(positions.content.x);
  expect(positions.close.x).toBeGreaterThan(positions.content.x);
});

test("title-only notices fit their text and center the title between the controls", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await installPushFixture(page, (query) =>
    query.includes("status{") ? { status: adminStatus } : config,
  );
  await page.route("**/graphql", async (route) => {
    const { query } = route.request().postDataJSON();
    await route.fulfill({
      json: {
        data: query.includes("status{") ? { status: adminStatus } : config,
      },
    });
  });
  await page.goto("/#/chats");
  await expect(
    page.getByRole("heading", { name: "Neue Unterhaltung" }),
  ).toBeVisible();

  const showNotice = (title: string) =>
    page.evaluate((detail) => {
      window.dispatchEvent(new CustomEvent("zentrale:notice", { detail }));
    }, title);
  const toast = page.locator('[data-slot="toast"]');
  const shortNotice = toast.filter({ hasText: "Erfolgreich" });
  await showNotice("Erfolgreich");
  await expect(shortNotice).toBeVisible();

  const geometry = await shortNotice.evaluate((card) => {
    const bounds = (slot: string) =>
      card.querySelector(`[data-slot="${slot}"]`)!.getBoundingClientRect();
    const middle = ({ y, height }: DOMRect) => y + height / 2;
    const icon = bounds("toast-indicator");
    const title = bounds("toast-title");
    const close = bounds("toast-close");
    const box = card.getBoundingClientRect();
    return {
      width: box.width,
      right: box.right,
      top: box.top,
      height: box.height,
      closeWidth: close.width,
      centerOffsets: [
        middle(icon) - middle(title),
        middle(close) - middle(title),
      ],
    };
  });

  expect(geometry.width).toBeLessThan(250);
  expect(geometry.height).toBeLessThan(60);
  expect(geometry.top).toBeLessThan(50);
  expect(geometry.right).toBeCloseTo(1264, 0);
  expect(geometry.closeWidth).toBeGreaterThanOrEqual(24);
  expect(geometry.closeWidth).toBeLessThan(40);
  expect(geometry.centerOffsets.every((offset) => Math.abs(offset) < 2)).toBe(
    true,
  );
  await shortNotice
    .getByRole("button", { name: "Benachrichtigung schließen" })
    .click();
  await expect(shortNotice).toHaveCount(0);

  await page.setViewportSize({ width: 320, height: 700 });
  const longTitle = "Eine längere Bestätigung ohne weiteren Beschreibungstext";
  await showNotice(longTitle);
  const longNotice = toast.filter({ hasText: longTitle });
  await expect(longNotice).toBeVisible();
  const box = (await longNotice.boundingBox())!;
  expect(box.width).toBeGreaterThan(geometry.width);
  expect(box.x).toBeGreaterThanOrEqual(15);
  expect(box.x + box.width).toBeLessThanOrEqual(305);
});

test("catalog keeps the chosen provider when an earlier result arrives late", async ({
  page,
}) => {
  const sources = [
    privateProvider,
    { id: "second-provider", name: "Second", personal: true },
  ];
  const reads = (query: string) => {
    if (query.includes("status{")) return { status: adminStatus };
    if (query.includes("shortChatModelOptions"))
      return {
        shortChatModelOptions: { presets, defaults: { main: alpha } },
        modelProviders: sources,
      };
    return config;
  };
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await installPushFixture(page, reads);
  let release!: () => void;
  const wait = new Promise<void>((done) => {
    release = done;
  });
  let first = false;
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    if (!query.includes("models(providerId:"))
      return route.fulfill({ json: { data: reads(query) } });
    const old = variables.providerId === privateProvider.id;
    if (old) {
      first = true;
      await wait;
    }
    const name = old ? "Old model" : "Chosen model";
    return route.fulfill({
      json: {
        data: {
          models: [
            {
              ...privateModel,
              id: "same-id",
              providerId: variables.providerId,
              name,
            },
          ],
        },
      },
    });
  });
  await page.goto("/#/chats");
  await page
    .getByRole("button", { name: "Unterhaltungsaktionen", exact: true })
    .click();
  await page
    .getByRole("menuitem", { name: "Persönliches Modell", exact: true })
    .click();
  const chooser = page.getByRole("dialog", { name: "Persönliches Modell" });
  await expect.poll(() => first).toBe(true);
  await chooser
    .getByRole("combobox", { name: "Provider" })
    .selectOption({ index: 1 });
  const list = chooser.getByRole("listbox");
  await expect(list).toContainText("Chosen model");
  const delivered = page.waitForResponse(
    (r) =>
      r.request().postData()?.includes("models(providerId:") === true &&
      r.request().postDataJSON().variables.providerId === privateProvider.id,
  );
  release();
  await (await delivered).finished();
  await expect(list.getByRole("option")).toHaveCount(1);
  await expect(list).not.toContainText("Old model");
  await chooser.getByRole("button", { name: "Weiter" }).click();
  await expect(chooser).toContainText("Second");
  await expect(chooser).not.toContainText("Old model");
  await chooser.getByRole("button", { name: "Auswahl übernehmen" }).click();
  await expect(chooser).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: /Chosen model/ }),
  ).toBeVisible();
});
