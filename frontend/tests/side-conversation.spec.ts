import { expect, test, type Page, type WebSocketRoute } from "@playwright/test";

import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";
import { openComposerCommand } from "./fixtures/composer";
import { installPushFixture } from "./fixtures/push-fixture";
import { agent, config, project, transcript } from "./fixtures/visual-data";

async function sideFixture(page: Page, answer = true) {
  const questions: { id: string; text: string }[] = [];
  const mainFrames: string[] = [];
  const connections: WebSocketRoute[] = [];
  let closed = 0;

  page.on("websocket", (socket) => {
    if (!socket.url().includes("/side/")) {
      socket.on("framesent", (frame) => mainFrames.push(String(frame.payload)));
    }
  });
  await installPushFixture(page, (query) => {
    if (query.includes("status{")) {
      return {
        status: {
          authenticated: true,
          needsSetup: false,
          githubConnected: false,
        },
      };
    }
    if (isTranscriptQuery(query)) {
      return bootstrapData(query, {
        ...transcript,
        agent,
        questions: [],
        jobs: [],
      });
    }
    return config;
  });
  await page.route("**/graphql", async (route) => {
    const { query } = route.request().postDataJSON();
    const data = query.includes("status{")
      ? {
          status: {
            authenticated: true,
            needsSetup: false,
            githubConnected: false,
          },
        }
      : isTranscriptQuery(query)
        ? bootstrapData(query, {
            ...transcript,
            agent,
            questions: [],
            jobs: [],
          })
        : config;
    await route.fulfill({ json: { data } });
  });
  await page.routeWebSocket("**/side/**", (socket) => {
    connections.push(socket);
    socket.onClose(() => {
      closed++;
    });
    socket.onMessage((raw) => {
      const message = JSON.parse(String(raw));
      questions.push(message);
      if (answer) {
        socket.send(
          JSON.stringify({ type: "delta", id: message.id, text: "Geprüfte " }),
        );
        socket.send(
          JSON.stringify({
            type: "done",
            id: message.id,
            text: "Geprüfte Messung aus dem Unteragenten. <img src=x onerror=alert(1)>",
          }),
        );
      }
    });
    socket.send(JSON.stringify({ type: "ready", readOnly: true }));
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  return { questions, mainFrames, connections, closed: () => closed };
}

test("/side answers in a temporary drawer without steering the main agent", async ({
  page,
}) => {
  const fixture = await sideFixture(page);
  const composer = page.getByRole("textbox", {
    name: "Aufgabe oder neue Instruktion",
  });
  await composer.fill("/side Was meldet der Prüfagent?");
  expect(
    await page.evaluate(() => JSON.stringify(sessionStorage)),
  ).not.toContain("Was meldet der Prüfagent?");
  await composer.press("Enter");

  const drawer = page.getByRole("dialog", { name: "Nebenfrage (/side)" });
  await expect(drawer).toBeVisible();
  await expect
    .poll(async () => {
      const box = await drawer.boundingBox();
      const viewport = page.viewportSize();
      return (
        !!box &&
        !!viewport &&
        box.x > 0 &&
        box.x + box.width === viewport.width &&
        box.y === 0 &&
        box.height === viewport.height
      );
    })
    .toBe(true);
  await expect(composer).toBeEnabled();
  const send = page.getByRole("button", { name: "Nachricht senden" });
  await expect
    .poll(async () => {
      const button = await send.boundingBox();
      const box = await drawer.boundingBox();
      return !!button && !!box && button.x + button.width <= box.x;
    })
    .toBe(true);
  const history = drawer.getByRole("region", { name: "Nebenunterhaltung" });
  await expect(history.locator("[data-message-id]")).toHaveCount(2);
  await expect(drawer).toContainText("Geprüfte Messung aus dem Unteragenten.");
  await expect(drawer.locator("img")).toHaveCount(0);
  await expect(composer).toHaveValue("");
  expect(fixture.questions.map((question) => question.text)).toEqual([
    "Was meldet der Prüfagent?",
  ]);
  expect(fixture.mainFrames.join("\n")).not.toContain(
    "Was meldet der Prüfagent?",
  );

  const sideComposer = drawer.getByRole("textbox", {
    name: "Frage zum Hauptthread",
  });
  await expect(sideComposer).toHaveAttribute("rows", "1");
  await expect(sideComposer).toHaveAttribute(
    "placeholder",
    "Schreib eine Nachricht …",
  );
  await sideComposer.fill("Und welcher Test?");
  const sideSend = drawer.getByRole("button", { name: "Nebenfrage senden" });
  await expect(sideSend).toHaveCSS(
    "border-radius",
    await send.evaluate((button) => getComputedStyle(button).borderRadius),
  );
  await sideSend.click();
  await expect.poll(() => fixture.questions.length).toBe(2);
  expect(fixture.connections).toHaveLength(1);

  const close = drawer.getByRole("button", { name: "Schließen", exact: true });
  await expect(close).toHaveText("");
  await expect(close.locator("svg")).toBeVisible();
  await close.click();
  await expect(drawer).toHaveCount(0);
  await expect.poll(fixture.closed).toBe(1);

  await openComposerCommand(page, "side");
  await expect(drawer).toBeVisible();
  await expect(drawer).not.toContainText("Was meldet der Prüfagent?");
  expect(fixture.questions).toHaveLength(2);
});

test("side conversation controls follow the selected UI language", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "en"));
  await sideFixture(page);
  await openComposerCommand(page, "side");

  const drawer = page.getByRole("dialog", { name: "Side question (/side)" });
  await expect(drawer).toBeVisible();
  await expect
    .poll(() => drawer.boundingBox())
    .toEqual({
      x: 0,
      y: 0,
      width: 390,
      height: 844,
    });
  await expect(drawer).not.toContainText("Read-only access · temporary");
  await expect(
    drawer.getByRole("textbox", {
      name: "Question about the main thread",
    }),
  ).toBeVisible();
  await expect(
    drawer.getByRole("button", { name: "Send side question" }),
  ).toBeVisible();
});

test("side chat follows new output until the reader scrolls back", async ({
  page,
}) => {
  const fixture = await sideFixture(page, false);
  await openComposerCommand(page, "side");
  const drawer = page.getByRole("dialog", { name: "Nebenfrage (/side)" });
  const composer = drawer.getByRole("textbox", {
    name: "Frage zum Hauptthread",
  });
  await composer.fill("Zeig mir die Ergebnisse.");
  await composer.press("Enter");
  await expect.poll(() => fixture.questions.length).toBe(1);

  const id = fixture.questions[0].id;
  const scroll = drawer.getByRole("region", { name: "Nebenunterhaltung" });
  // Use Markdown hard breaks so the fixture overflows even on wide screens.
  const text = Array.from(
    { length: 90 },
    (_, index) => `Ergebnis ${index + 1}`,
  ).join("  \n");
  fixture.connections[0].send(JSON.stringify({ type: "delta", id, text }));
  await expect(scroll).toContainText("Ergebnis 90");
  const remaining = () =>
    scroll.evaluate(({ scrollHeight, clientHeight, scrollTop }) =>
      Math.round(scrollHeight - clientHeight - scrollTop),
    );
  await expect.poll(remaining).toBe(0);
  await expect(composer).toBeInViewport();

  await scroll.evaluate((container) => {
    container.scrollTop = 0;
  });
  const jump = drawer.getByRole("button", { name: "Zu neuesten Einträgen ↓" });
  await expect(jump).toBeVisible();
  const answer = text + "\nLetztes Ergebnis";
  fixture.connections[0].send(
    JSON.stringify({ type: "done", id, text: answer }),
  );
  await expect(scroll).toContainText("Letztes Ergebnis");
  expect(await scroll.evaluate((container) => container.scrollTop)).toBe(0);

  await jump.click();
  await expect.poll(remaining).toBe(0);
});

test("closing /side cancels its socket even while an answer is running", async ({
  page,
}) => {
  const fixture = await sideFixture(page, false);
  await openComposerCommand(page, "side");
  const drawer = page.getByRole("dialog", { name: "Nebenfrage (/side)" });
  await drawer
    .getByRole("textbox", { name: "Frage zum Hauptthread" })
    .fill("Laufende Frage");
  await drawer.getByRole("button", { name: "Nebenfrage senden" }).click();
  await expect(drawer).toContainText("Antwort wird vorbereitet");
  await drawer.getByRole("button", { name: "Schließen", exact: true }).click();
  await expect.poll(fixture.closed).toBe(1);
  expect(fixture.connections).toHaveLength(1);
});

test("page hide closes /side and does not replay on a restored page", async ({
  page,
}) => {
  const fixture = await sideFixture(page);
  await openComposerCommand(page, "side");
  await expect(
    page.getByRole("dialog", { name: "Nebenfrage (/side)" }),
  ).toBeVisible();
  await expect.poll(() => fixture.connections.length).toBe(1);
  await page.evaluate(() =>
    dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true })),
  );
  await expect.poll(fixture.closed).toBe(1);
  await expect(page.getByRole("dialog")).toContainText(
    "Nebenunterhaltung beendet",
  );
  expect(fixture.questions).toHaveLength(0);
});

test("leaving before Wasm loads never starts a side question later", async ({
  page,
}) => {
  let resume!: () => void;
  const loading = new Promise<void>((done) => {
    resume = done;
  });
  await page.route("**/app/zentrale_web.js", async (route) => {
    await loading;
    await route.continue();
  });
  const fixture = await sideFixture(page);
  const composer = page.getByRole("textbox", {
    name: "Aufgabe oder neue Instruktion",
  });
  await composer.fill("/side Verwerfen");
  await composer.press("Enter");
  await expect(page.getByRole("dialog")).toContainText(
    "Nebenunterhaltung wird geöffnet",
  );
  await page.evaluate(() =>
    dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true })),
  );
  await expect(page.getByRole("dialog")).toContainText(
    "Nebenunterhaltung beendet",
  );
  resume();
  await page.evaluate(async () => {
    const rust = await import("/app/" + "zentrale_web.js");
    await rust.default();
  });
  expect(fixture.connections).toHaveLength(0);
});

test("/side honors the configured preview base", async ({ page }) => {
  const fixture = await sideFixture(page);
  await page.evaluate(() => {
    (
      globalThis as typeof globalThis & { __ZENTRALE_PREVIEW_BASE__?: string }
    ).__ZENTRALE_PREVIEW_BASE__ = "/preview/";
  });
  await openComposerCommand(page, "side");
  await expect.poll(() => fixture.connections.length).toBe(1);
  expect(fixture.connections[0].url()).toContain(`/preview/side/${agent.id}`);
});
