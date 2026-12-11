import { expect, test, type Page } from "@playwright/test";

import {
  composerCommand,
  composerCommands,
  commandSuggestions,
} from "../src/composer-commands";
import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";
import { installPushFixture } from "./fixtures/push-fixture";
import { agent, config, project, transcript } from "./fixtures/visual-data";
import { openComposerCommand } from "./fixtures/composer";

test("the command registry drives matching and dispatch without changing requests", async () => {
  expect(new Set(composerCommands.map((command) => command.name)).size).toBe(
    composerCommands.length,
  );
  expect(commandSuggestions("/").map((command) => command.name)).toEqual([
    "side",
    "continue",
    "stop",
  ]);
  expect(commandSuggestions("/co").map((command) => command.name)).toEqual([
    "continue",
  ]);
  for (const input of [
    "hello",
    "/unknown",
    "/side question",
    "/tmp/file",
    "a\n/stop",
  ]) {
    expect(commandSuggestions(input)).toEqual([]);
  }

  const effects: string[] = [];
  const context = {
    side: (question: string) => {
      effects.push(`side:${question}`);
    },
    resume: async () => {
      effects.push("resume");
    },
    stop: async () => {
      effects.push("stop");
    },
  };
  for (const input of ["/side How?", "/continue", "/stop"]) {
    const parsed = composerCommand(input)!;
    expect(await parsed.command.execute(context, parsed.args)).toBe(true);
  }

  expect(effects).toEqual(["side:How?", "resume", "stop"]);
  expect(composerCommand("/stopper")).toBeUndefined();
});

async function commandFixture(
  page: Page,
  messages: typeof transcript.messages = [],
  olderPrompts: Record<string, string>[] = [],
) {
  const current = { ...agent, status: "running" };
  const actions: string[] = [];
  const submissions: Record<string, unknown>[] = [];
  const historyRequests: Record<string, unknown>[] = [];
  const resolve = (query: string, variables: Record<string, unknown>) => {
    if (query.includes("status{"))
      return { status: { authenticated: true, needsSetup: false } };

    if (query.includes("stopAgent(")) {
      actions.push("stop");
      current.status = "stopped";
      return { stopAgent: true };
    }

    if (query.includes("resetProjectVM(")) {
      expect(variables.projectId).toBe(project.id);
      actions.push("reset-vm");
      return { resetProjectVM: true };
    }

    if (query.includes("resumeInputs(")) {
      actions.push("continue");
      current.status = "running";
      return { resumeInputs: true };
    }

    if (query.includes("submitInput(")) {
      submissions.push(variables);
      return {
        submitInput: {
          ...variables,
          status: "queued",
          projectId: project.id,
          createdAt: new Date().toISOString(),
          deliveredAt: "",
          attachments: [],
        },
      };
    }

    if (query.includes("promptsOnly:true")) {
      historyRequests.push(variables);
      return { messages: olderPrompts };
    }
    if (isTranscriptQuery(query))
      return bootstrapData(query, {
        ...transcript,
        agent: current,
        messages,
        recentMessages: [],
        questions: [],
        jobs: [],
        goal: null,
        agentInputs: [],
      });

    return config;
  };
  await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    await route.fulfill({ json: { data: resolve(query, variables ?? {}) } });
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);

  return {
    actions,
    submissions,
    historyRequests,
    composer: page.getByRole("textbox", {
      name: "Aufgabe oder neue Instruktion",
    }),
  };
}

test("the compact project composer sends by button or keyboard", async ({
  page,
}) => {
  const { composer, submissions } = await commandFixture(page);
  await expect(composer).toHaveAttribute("rows", "1");
  await expect(composer).toHaveAttribute(
    "placeholder",
    "Schreib eine Nachricht …",
  );
  const form = composer.locator("xpath=ancestor::form");
  const send = form.getByRole("button", { name: "Nachricht senden" });
  await expect(send).toBeDisabled();
  await expect(
    form.getByRole("button", {
      name: /Nebenfrage|Teamwork|Agent stoppen|Starten/,
    }),
  ).toHaveCount(0);

  await composer.fill("Eine normale Aufgabe");
  await composer.press("Shift+Enter");
  await expect(composer).toHaveValue("Eine normale Aufgabe\n");
  expect(submissions).toHaveLength(0);
  await composer.press("Enter");
  await expect.poll(() => submissions.length).toBe(1);
  expect(submissions[0].text).toBe("Eine normale Aufgabe\n");

  await composer.fill("Eine weitere Aufgabe");
  await send.click();
  await expect.poll(() => submissions.length).toBe(2);
  expect(submissions[1]).toMatchObject({
    text: "Eine weitere Aufgabe",
    mode: "steer",
  });
  await composer.press("ArrowUp");
  await expect(composer).toHaveValue("Eine weitere Aufgabe");
  expect(submissions).toHaveLength(2);
});

test("prompt history preserves drafts and cursor keys inside recalled text", async ({
  page,
}) => {
  const latest = "Letzter Prompt\nmit zweiter Zeile";
  const earlier = "Vorletzter Prompt";
  const older = "Älterer Prompt";
  const userMessage = transcript.messages[0];
  const { composer, historyRequests, submissions } = await commandFixture(
    page,
    [
      { ...userMessage, id: "earlier", content: earlier },
      { ...userMessage, id: "latest", content: latest },
      ...Array.from({ length: 98 }, (_, index) => ({
        ...transcript.messages[1],
        id: `reply-${index}`,
      })),
    ],
    [{ id: "older", content: older }],
  );
  const caret = (start: number, end = start) =>
    composer.evaluate(
      (field: HTMLTextAreaElement, range) => field.setSelectionRange(...range),
      [start, end] as const,
    );

  // Even matching text is a fresh draft until it was recalled by the keys.
  await composer.fill(latest);
  await caret(0);
  await composer.press("ArrowUp");
  await expect(composer).toHaveValue(latest);
  await composer.fill("");
  await composer.press("ArrowUp");
  await expect(composer).toHaveValue(latest);
  expect(
    await composer.evaluate(
      (field: HTMLTextAreaElement) => field.selectionStart,
    ),
  ).toBe(latest.length);

  await caret(18);
  await composer.press("ArrowUp");
  await expect(composer).toHaveValue(latest);
  expect(
    await composer.evaluate(
      (field: HTMLTextAreaElement) => field.selectionStart,
    ),
  ).toBeLessThan(18);
  await caret(0, 5);
  await composer.press("ArrowUp");
  await expect(composer).toHaveValue(latest);
  await caret(0);
  await composer.press("ArrowUp");
  await expect(composer).toHaveValue(earlier);
  await composer.press("ArrowUp");
  await expect(composer).toHaveValue(older);
  expect(historyRequests).toEqual([{ id: agent.id, beforeId: "earlier" }]);

  await composer.press("ArrowDown");
  await expect(composer).toHaveValue(earlier);
  await composer.press("ArrowDown");
  await expect(composer).toHaveValue(latest);
  await composer.press("ArrowDown");
  await expect(composer).toHaveValue("");

  await composer.press("ArrowUp");
  await composer.press("Space");
  await composer.press("ArrowUp");
  await expect(composer).toHaveValue(latest + " ");
  expect(submissions).toHaveLength(0);
});

test("native HeroUI suggestions support filtering, arrows and lifecycle commands", async ({
  page,
}) => {
  const { composer, actions, submissions } = await commandFixture(page);
  await composer.fill("/");
  const menu = page.getByRole("listbox", { name: "Befehle" });
  await expect(menu.getByRole("option")).toHaveCount(3);
  await composer.press("ArrowDown");
  await composer.press("Enter");
  await expect.poll(() => actions).toEqual(["continue"]);
  await expect(composer).toHaveValue("");
  await expect(menu).toHaveCount(0);
  expect(submissions).toHaveLength(0);

  await composer.fill("/sto");
  await expect(menu.getByRole("option")).toHaveCount(1);
  await menu.getByRole("option", { name: /\/stop/ }).click();
  await expect.poll(() => actions).toEqual(["continue", "stop"]);
  expect(submissions).toHaveLength(0);
});

test("Escape preserves the draft and ordinary Tab still queues instructions", async ({
  page,
}) => {
  const { composer, submissions, actions } = await commandFixture(page);
  await composer.fill("/s");
  await expect(page.getByRole("listbox", { name: "Befehle" })).toBeVisible();
  await composer.press("Escape");
  await expect(page.getByRole("listbox", { name: "Befehle" })).toHaveCount(0);
  await expect(composer).toHaveValue("/s");
  expect(actions).toHaveLength(0);

  await composer.fill("Später prüfen");
  await composer.press("Tab");
  await expect.poll(() => submissions.length).toBe(1);
  expect(submissions[0].mode).toBe("queue");
});

test("the project menu offers Stop, removal and VM reset while the agent works", async ({
  page,
}) => {
  const { actions } = await commandFixture(page);
  const header = page.getByRole("group", { name: "Agentensteuerung" });
  await expect(
    header.getByRole("heading", { name: project.name, exact: true }),
  ).toHaveCount(0);
  await expect(
    header.getByRole("button", { name: /Neue Unterhaltung/ }),
  ).toHaveCount(0);
  await header
    .getByRole("button", { name: "Projektaktionen", exact: true })
    .click();
  const menu = page.getByRole("menu", { name: "Projektaktionen" });
  await expect(
    menu.getByRole("menuitem", { name: "Als HTML exportieren", exact: true }),
  ).toBeEnabled();
  await expect(
    menu.getByRole("menuitem", { name: "Projekt umziehen", exact: true }),
  ).toBeVisible();
  await expect(
    menu.getByRole("menuitem", { name: "Modelle ändern", exact: true }),
  ).toBeEnabled();
  await expect(
    menu.getByRole("menuitem", { name: "Agent entfernen", exact: true }),
  ).toBeEnabled();
  await expect(
    menu.getByRole("menuitem", {
      name: "Projekt-VM zurücksetzen",
      exact: true,
    }),
  ).toBeVisible();
  for (const name of [
    "Neue Unterhaltung",
    "Projekteinstellungen",
    "Editorverbindung",
    "Agentendetails",
    "Umbenennen",
    "Auto-Approver ↗",
  ]) {
    await expect(menu.getByRole("menuitem", { name, exact: true })).toHaveCount(
      0,
    );
  }

  await page.keyboard.press("Escape");
  await header.getByRole("button", { name: "Stoppen", exact: true }).click();
  await expect.poll(() => actions).toEqual(["stop"]);
});

test("project VM reset requires explicit user confirmation and supports cancellation", async ({
  page,
}) => {
  const { actions } = await commandFixture(page);
  const header = page.getByRole("group", { name: "Agentensteuerung" });
  async function openReset() {
    await header
      .getByRole("button", { name: "Projektaktionen", exact: true })
      .click();
    await page
      .getByRole("menu", { name: "Projektaktionen" })
      .getByRole("menuitem", { name: "Projekt-VM zurücksetzen", exact: true })
      .click();
  }
  await header.getByRole("button", { name: "Stoppen", exact: true }).click();
  await expect.poll(() => actions).toEqual(["stop"]);
  await openReset();
  const dialog = page.getByRole("dialog", { name: "Aktion bestätigen" });
  await expect(dialog).toContainText("Projektdateien bleiben erhalten");
  await dialog.getByRole("button", { name: "Abbrechen", exact: true }).click();
  expect(actions).toEqual(["stop"]);
  await openReset();
  await dialog
    .getByRole("button", { name: "Projekt-VM zurücksetzen", exact: true })
    .click();
  await expect.poll(() => actions).toEqual(["stop", "reset-vm"]);
});

test("ArrowUp and Escape reopening use native focus without losing the draft", async ({
  page,
}) => {
  const { composer, actions } = await commandFixture(page);
  const menu = page.getByRole("listbox", { name: "Befehle" });
  await composer.fill("/s");
  await expect(menu.getByRole("option")).toHaveCount(2);
  await composer.press("Escape");
  await expect(menu).toHaveCount(0);
  await composer.press("ArrowDown");
  await expect(menu).toBeVisible();
  await expect(composer).toHaveValue("/s");

  await composer.fill("/st");
  await composer.press("ArrowUp");
  await composer.press("Enter");
  await expect.poll(() => actions).toEqual(["stop"]);
  await expect(composer).toBeFocused();
});

test("Shift+Enter and IME Enter never execute a highlighted command", async ({
  page,
}) => {
  const { composer, actions, submissions } = await commandFixture(page);
  await composer.fill("/stop");
  await expect(page.getByRole("listbox", { name: "Befehle" })).toBeVisible();
  await composer.dispatchEvent("keydown", {
    key: "Enter",
    code: "Enter",
    isComposing: true,
  });
  await expect(composer).toHaveValue("/stop");
  expect(actions).toEqual([]);

  await composer.press("Shift+Enter");
  await expect(composer).toHaveValue("/stop\n");
  await expect(page.getByRole("listbox", { name: "Befehle" })).toHaveCount(0);
  expect(actions).toEqual([]);
  expect(submissions).toEqual([]);
});

test("a failed lifecycle command retains its draft and can be retried", async ({
  page,
}) => {
  const { composer, actions, submissions } = await commandFixture(page);
  let fail = true;
  await page.route("**/graphql", async (route) => {
    const { query } = route.request().postDataJSON();
    if (query.includes("stopAgent(") && fail) {
      await route.fulfill({
        json: { errors: [{ message: "Stop vorübergehend fehlgeschlagen" }] },
      });
      return;
    }

    await route.fallback();
  });

  await openComposerCommand(page, "stop");
  await expect(
    page.getByText("Stop vorübergehend fehlgeschlagen"),
  ).toBeVisible();
  await expect(composer).toHaveValue("/stop");
  expect(actions).toEqual([]);
  expect(submissions).toEqual([]);

  fail = false;
  await composer.press("Enter");
  await expect.poll(() => actions).toEqual(["stop"]);
  await expect(composer).toHaveValue("");
});

test("the English command menu fits above the compact mobile composer", async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "en"));
  const { actions } = await commandFixture(page);
  const composer = page.getByRole("textbox", {
    name: "Task or new instruction",
  });
  await composer.fill("/s");
  const menu = page.getByRole("listbox", { name: "Commands" });
  await expect(menu.getByRole("option")).toHaveCount(2);
  await expect(menu).toContainText("Stop the current agent");
  const menuBounds = (await menu.boundingBox())!;
  const inputBounds = (await composer.boundingBox())!;
  expect(menuBounds.x).toBeGreaterThanOrEqual(0);
  expect(menuBounds.x + menuBounds.width).toBeLessThanOrEqual(390);
  expect(menuBounds.y + menuBounds.height).toBeLessThanOrEqual(inputBounds.y);
  await page.screenshot({ path: testInfo.outputPath("commands-mobile.png") });

  await composer.fill("/stop");
  await composer.press("Enter");
  await expect.poll(() => actions).toEqual(["stop"]);
});
