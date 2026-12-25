import { expect, test, type Page, type WebSocketRoute } from "@playwright/test";
import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";
import { installPushFixture } from "./fixtures/push-fixture";
import { mkdir, writeFile } from "node:fs/promises";

import {
  agent,
  agents,
  config,
  project,
  transcript,
} from "./fixtures/visual-data";
import type { AgentInput } from "../src/generated";

async function connectionFixture(page: Page) {
  const state = {
    offline: false,
    proxyStatus: 0,
    failures: 0,
    socketFailures: 0,
    mutations: 0,
    queryError: "",
    configDelay: 0,
    configReads: 0,
    preparations: 0,
    projectName: project.name,
  };
  const receiptIDs: string[] = [];
  const accepted: AgentInput[] = [];
  const streamURLs: string[] = [];
  let socket: WebSocketRoute | undefined;
  let eventId = 0;
  const resolve = async (
    query: string,
    variables: Record<string, any> = {},
  ) => {
    if (state.queryError && isTranscriptQuery(query)) {
      throw new Error(state.queryError);
    }

    if (query.includes("submitInput(")) {
      const receipt: AgentInput = {
        lineageId: "",
        id: variables.id,
        agentId: variables.agentId,
        text: variables.text,
        mode: variables.mode,
        attachmentIds: variables.attachmentIds ?? [],
        attachments: [],
        projectId: project.id,
        status: "pending",
        createdAt: new Date().toISOString(),
        deliveredAt: "0001-01-01T00:00:00Z",
      };
      if (!accepted.some((input) => input.id === receipt.id))
        accepted.push(receipt);

      return { submitInput: receipt };
    }

    const data = query.includes("status{")
      ? {
          status: {
            needsSetup: false,
            authenticated: true,
            githubConnected: false,
          },
        }
      : isTranscriptQuery(query)
        ? { ...transcript, questions: [], jobs: [], agentInputs: accepted }
        : query.includes("agents:conversations(workspaceId:")
          ? { project, agents }
          : config;

    if (data === config) {
      const snapshot = {
        ...config,
        projects: config.projects.map((item) => ({
          ...item,
          name: state.projectName,
        })),
      };
      return snapshot;
    }
    return bootstrapData(query, data);
  };
  const push = await installPushFixture(page, resolve, (connection) => {
    socket = connection;
    streamURLs.push(connection.url());
    if (state.offline) {
      state.socketFailures++;
      connection.close({ code: 1013, reason: "Fixture server offline" });
      return false;
    } else if (connection.url().endsWith("after=latest")) {
      connection.send(JSON.stringify({ id: 0, type: "sync" }));
    }
  });
  await page.route("**/graphql", async (route) => {
    const { query, variables = {} } = route.request().postDataJSON();
    if (query.trimStart().startsWith("mutation")) state.mutations++;
    if (query.includes("prepareAgent")) state.preparations++;
    if (query.includes("submitInput(")) receiptIDs.push(variables.id);
    if (state.offline) {
      state.failures++;
      if (state.proxyStatus)
        return route.fulfill({
          status: state.proxyStatus,
          contentType: "text/html",
          body: "<h1>Proxy unavailable</h1>",
        });
      return route.abort("internetdisconnected");
    }
    try {
      const data = await resolve(query, variables);
      if (query.trimStart().startsWith("mutation")) await push.push();
      if (
        /\bprojects\s*\(/.test(query) &&
        !query.trimStart().startsWith("mutation")
      ) {
        state.configReads++;
        await new Promise((done) => setTimeout(done, state.configDelay));
      }
      await route.fulfill({ json: { data } });
    } catch (error) {
      await route.fulfill({
        json: { errors: [{ message: (error as Error).message }] },
      });
    }
  });

  return {
    state,
    receiptIDs,
    streamURLs,
    subscriptionFrames: push.frames,
    disconnect: () => push.close(socket!),
    engineFrame: (type: "sync" | "message") =>
      socket!.send(JSON.stringify({ id: ++eventId, type })),
    refresh: async () => {
      await expect.poll(() => Boolean(socket)).toBe(true);
      if (state.offline) {
        state.socketFailures++;
        push.close(socket!);
      } else {
        socket!.send(JSON.stringify({ id: ++eventId }));
        await push.push();
      }
    },
  };
}

test("authenticated reload completes slow reads during an event burst without cancelling them", async ({
  page,
}) => {
  const fixture = await connectionFixture(page);
  fixture.state.configDelay = 500;
  const cancelled: string[] = [];
  page.on("requestfailed", (request) => {
    if (request.url().endsWith("/graphql"))
      cancelled.push(request.failure()?.errorText ?? "failed");
  });
  for (const reload of [false, true]) {
    if (reload) await page.reload();
    else await page.goto("/#/projects");
    await expect.poll(() => fixture.state.configReads).toBeGreaterThan(0);
    fixture.state.projectName = reload ? "Reload updated" : "Initial updated";
    // Space events across tasks, while the first configuration read is pending.
    for (let i = 0; i < 30; i++) {
      await fixture.refresh();
      await page.waitForTimeout(5);
    }
    await expect(
      page.getByRole("heading", { name: "Projekte", exact: true }),
    ).toBeVisible();
    await page.waitForTimeout(1100);
    await expect(
      page.getByText(fixture.state.projectName, { exact: true }).first(),
    ).toBeVisible();
    expect(cancelled).toEqual([]);
    // Exactly two initial HTTP reads (sidebar and projects), with
    // state changes delivered by subscriptions even while HTTP is pending.
    expect(fixture.state.configReads).toBe(2);
    expect(
      fixture.subscriptionFrames.filter((frame) => frame.type === "subscribe")
        .length,
    ).toBeGreaterThanOrEqual(3);
    fixture.state.configReads = 0;
  }
});

test("raw engine frames do not reload HTTP queries; subscription snapshots update state", async ({
  page,
}) => {
  const fixture = await connectionFixture(page);
  await page.goto("/#/projects");
  await expect(
    page.getByRole("heading", { name: "Projekte", exact: true }),
  ).toBeVisible();
  await expect.poll(() => fixture.state.configReads).toBe(2);
  await expect
    .poll(
      () =>
        fixture.subscriptionFrames.filter(
          (frame) =>
            frame.type === "subscribe" &&
            /\b(?:status\s*\{|projects\s*\()/.test(frame.query),
        ).length,
    )
    .toBe(3);
  const reads = fixture.state.configReads;
  const subscriptions = fixture.subscriptionFrames.filter(
    (frame) => frame.type === "subscribe",
  ).length;
  fixture.state.projectName = "Only the pushed snapshot updates this name";
  fixture.engineFrame("sync");
  fixture.engineFrame("message");
  await page.waitForTimeout(250);
  expect(fixture.state.configReads).toBe(reads);
  expect(
    fixture.subscriptionFrames.filter((frame) => frame.type === "subscribe"),
  ).toHaveLength(subscriptions);
  await expect(
    page.getByText(fixture.state.projectName, { exact: true }),
  ).toHaveCount(0);
  await fixture.refresh();
  await expect(
    page.getByText(fixture.state.projectName, { exact: true }).first(),
  ).toBeVisible();
  expect(fixture.state.configReads).toBe(reads);
});

test("fresh loads request a watermark and reconnects resume at the last event", async ({
  page,
}) => {
  const fixture = await connectionFixture(page);
  await page.goto("/");
  await expect.poll(() => fixture.streamURLs.length).toBe(1);
  expect(fixture.streamURLs[0]).toMatch(/after=latest$/);
  // Even an empty store's watermark (zero) is a known cursor, not a fresh load.
  fixture.disconnect();
  await expect.poll(() => fixture.streamURLs.length).toBe(2);
  expect(fixture.streamURLs[1]).toMatch(/after=0$/);
  await fixture.refresh();
  await page.waitForTimeout(100);
  fixture.disconnect();
  await expect.poll(() => fixture.streamURLs.length).toBe(3);
  expect(fixture.streamURLs[2]).toMatch(/after=1$/);
});

for (const variant of [
  {
    name: "desktop-de-light",
    width: 1440,
    height: 900,
    locale: "de",
    theme: "light",
  },
  {
    name: "mobile-en-dark",
    width: 390,
    height: 844,
    locale: "en",
    theme: "dark",
  },
]) {
  test(`one network notification, retained work and automatic recovery: ${variant.name}`, async ({
    page,
  }) => {
    await page.setViewportSize(variant);
    await page.addInitScript(({ locale, theme }) => {
      localStorage.setItem("zentrale-locale", locale);
      localStorage.setItem("zentrale-theme", theme);
    }, variant);
    const fixture = await connectionFixture(page);
    const english = variant.locale === "en";
    const pageErrors: string[] = [];
    page.on("pageerror", (error) => pageErrors.push(error.message));
    await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
    const timeOrigin = await page.evaluate(() => performance.timeOrigin);
    const input = page.getByRole("textbox", {
      name: english
        ? "Task or new instruction"
        : "Aufgabe oder neue Instruktion",
    });
    const message = page.getByText(transcript.messages[0].content, {
      exact: true,
    });

    await expect(message).toBeVisible();

    await input.fill(
      "Diese noch nicht gesendete Aufgabe muss erhalten bleiben.",
    );

    fixture.state.proxyStatus = english ? 404 : 503;
    fixture.state.offline = true;
    await fixture.refresh();
    const notification = page.locator(
      '[data-slot="toast"]:not([data-exiting])',
    );

    await expect(notification).toHaveCount(1);
    await expect(notification).toContainText(
      english ? "Connection interrupted" : "Verbindung unterbrochen",
    );
    // Reconnection is a WebSocket operation, not repeated HTTP query reads.
    await expect
      .poll(() => fixture.state.socketFailures)
      .toBeGreaterThanOrEqual(3);
    await expect(
      page.locator('[role="alert"]:not([data-slot="toast-content"])'),
    ).toHaveCount(0);
    await expect(
      page.getByText("Failed to fetch", { exact: true }),
    ).toHaveCount(0);
    await expect(message).toBeVisible();
    expect(await page.evaluate(() => performance.timeOrigin)).toBe(timeOrigin);
    await expect(input).toHaveValue(/noch nicht gesendete Aufgabe/);
    await expect(input).toBeFocused();
    await expect(
      page.getByRole("heading", { name: project.name, exact: true }),
    ).toHaveCount(0);

    // Durable messages are retried with their original receipt ID; other
    // mutations are never replayed by the reconnection monitor.
    await input.press("Enter");

    await expect.poll(() => fixture.state.mutations).toBe(1);

    const retry = notification.getByRole("button", {
      name: english ? "Reconnect now" : "Jetzt verbinden",
    });
    await retry.click();

    await expect(notification).toHaveCount(1);

    await page.keyboard.press("Alt+t");

    await expect(
      page.getByRole("region", {
        name: english ? "Notifications" : "Benachrichtigungen",
      }),
    ).toBeFocused();

    const retryBounds = await retry.boundingBox();
    expect(retryBounds?.height).toBeGreaterThanOrEqual(44);
    expect(retryBounds?.width).toBeGreaterThanOrEqual(44);

    const close = notification.getByRole("button", {
      name: english ? "Dismiss notification" : "Benachrichtigung schließen",
    });
    const closeBounds = await close.boundingBox();
    expect(closeBounds?.height).toBeGreaterThanOrEqual(24);
    expect(closeBounds?.width).toBeGreaterThanOrEqual(24);
    expect(closeBounds?.height).toBeLessThan(40);
    expect(closeBounds?.width).toBeLessThan(40);

    await page.mouse.move(0, 0);
    await page.evaluate(() => scrollTo(0, 0));
    await page.evaluate(() => document.fonts.ready);
    await mkdir("artifacts/ui", { recursive: true });
    await page.screenshot({ path: `artifacts/ui/network-${variant.name}.png` });

    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth - innerWidth,
      ),
    ).toBeLessThanOrEqual(1);

    // No click or reload is needed after the server becomes reachable again.
    fixture.state.offline = false;

    await expect(notification).toContainText(
      english ? "Connection restored" : "Wieder verbunden",
      { timeout: 12000 },
    );
    await expect(notification).toHaveCount(1);
    await expect(input).toHaveValue("");
    await expect(
      page.getByRole("region", {
        name: english ? "Message queue" : "Nachrichtenwarteschlange",
      }),
    ).toContainText("noch nicht gesendete Aufgabe");
    await expect(message).toBeVisible();
    // The durable outbox may retry while offline; readiness is server-owned,
    // never an extra preflight mutation on each submitted prompt.
    await expect.poll(() => fixture.state.mutations).toBeGreaterThanOrEqual(2);
    expect(fixture.state.preparations).toBe(0);
    expect(fixture.receiptIDs).toHaveLength(fixture.state.mutations);
    expect(new Set(fixture.receiptIDs).size).toBe(1);
    expect(await page.evaluate(() => performance.timeOrigin)).toBe(timeOrigin);
    expect(pageErrors).toEqual([]);

    await page.screenshot({
      path: `artifacts/ui/network-restored-${variant.name}.png`,
    });
    await writeFile(
      `artifacts/ui/notifications-${variant.name}.json`,
      JSON.stringify({
        captures: [
          { name: "network-interrupted", file: `network-${variant.name}.png` },
          {
            name: "network-restored",
            file: `network-restored-${variant.name}.png`,
          },
        ],
      }),
    );
    await notification
      .getByRole("button", {
        name: english ? "Dismiss notification" : "Benachrichtigung schließen",
      })
      .click();

    await expect(notification).toHaveCount(0);
  });
}

test("initially offline: one notification and a recoverable loading state", async ({
  page,
}) => {
  const { state } = await connectionFixture(page);
  state.offline = true;
  await page.goto("/");
  const notification = page.locator('[data-slot="toast"]:not([data-exiting])');

  await expect(notification).toHaveCount(1);
  await expect(
    page.getByText("Warten auf Verbindung …", { exact: true }),
  ).toBeVisible();
  await expect(
    page.locator('[role="alert"]:not([data-slot="toast-content"])'),
  ).toHaveCount(0);
  await expect(page.getByRole("progressbar")).toHaveCount(0);

  state.offline = false;
  await notification.getByRole("button", { name: "Jetzt verbinden" }).click();

  await expect(
    page.getByRole("heading", { name: "Neue Unterhaltung", exact: true }),
  ).toBeVisible();
  await expect(notification).toContainText("Wieder verbunden");
});

test("the session retry stays in the current document", async ({ page }) => {
  await connectionFixture(page);
  let unavailable = true;
  await page.route("**/graphql", (route) =>
    unavailable
      ? route.fulfill({
          status: 500,
          contentType: "text/html",
          body: "<h1>Session lookup failed</h1>",
        })
      : route.fallback(),
  );
  await page.goto("/");
  const timeOrigin = await page.evaluate(() => performance.timeOrigin);
  const retry = page.getByRole("button", { name: "Erneut verbinden" });
  await expect(retry).toBeVisible();
  unavailable = false;
  await retry.click();
  await expect(
    page.getByRole("heading", { name: "Neue Unterhaltung", exact: true }),
  ).toBeVisible();
  expect(await page.evaluate(() => performance.timeOrigin)).toBe(timeOrigin);
});

test("an asset reload does not navigate while the proxy is unavailable", async ({
  page,
}) => {
  const fixture = await connectionFixture(page);
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  const draft = page.getByRole("textbox", {
    name: "Aufgabe oder neue Instruktion",
  });
  await draft.fill("Keep this draft during the deployment.");
  const timeOrigin = await page.evaluate(() => performance.timeOrigin);
  await page.evaluate(() =>
    window.dispatchEvent(new Event("zentrale:asset-load-error")),
  );
  fixture.state.proxyStatus = 503;
  fixture.state.offline = true;
  const failed = page.waitForResponse(
    (response) =>
      new URL(response.url()).pathname === "/graphql" &&
      response.status() === 503,
  );
  await page.getByRole("button", { name: "Seite neu laden" }).click();
  await failed;
  await expect(
    page.getByText("Verbindung unterbrochen", { exact: true }),
  ).toBeVisible();
  await expect(draft).toHaveValue("Keep this draft during the deployment.");
  expect(await page.evaluate(() => performance.timeOrigin)).toBe(timeOrigin);

  fixture.state.offline = false;
  await expect(page.getByText("Wieder verbunden", { exact: true })).toBeVisible(
    { timeout: 12000 },
  );
  await expect(draft).toHaveValue("Keep this draft during the deployment.");
  expect(await page.evaluate(() => performance.timeOrigin)).toBe(timeOrigin);
});

test("application errors stay contextual and do not report a network interruption", async ({
  page,
}) => {
  const { state, refresh } = await connectionFixture(page);
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);

  await expect(
    page.getByText(transcript.messages[0].content, { exact: true }),
  ).toBeVisible();

  state.queryError =
    "Agentendaten konnten nicht gelesen werden. Erneut versuchen.";
  await refresh();

  await expect(
    page.locator('[role="alert"]:not([data-slot="toast-content"])'),
  ).toHaveCount(1);
  await expect(
    page.locator('[role="alert"]:not([data-slot="toast-content"])'),
  ).toContainText(state.queryError);
  await expect(page.locator('[data-slot="toast"]')).toHaveCount(0);
  await expect(
    page.getByText(transcript.messages[0].content, { exact: true }),
  ).toBeVisible();

  state.queryError = "";
  await page
    .getByRole("button", { name: "Erneut versuchen", exact: true })
    .click();

  await expect(
    page.locator('[role="alert"]:not([data-slot="toast-content"])'),
  ).toHaveCount(0);
});
