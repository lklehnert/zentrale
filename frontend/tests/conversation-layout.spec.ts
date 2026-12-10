import { expect, test } from "@playwright/test";
import {
  adminStatus,
  agent,
  agents,
  config,
  project,
  transcript,
} from "./fixtures/visual-data";
import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";

for (const childView of [false, true]) {
  test(`conversation layout: ${childView ? "short child footer stays at viewport bottom" : "project composer matches the short-chat layout and goal stays outside history"}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 2200, height: 1000 });
    await page.addInitScript(() =>
      localStorage.setItem("zentrale-locale", "de"),
    );
    const selected = childView
      ? { ...agent, id: "layout-child", role: "subagent", parentId: agent.id }
      : agent;
    const goal = {
      id: "layout-goal",
      agentId: selected.id,
      objective: "Aktives Layoutziel außerhalb des Arbeitslogs",
      origin: "agent",
      status: "active",
      requestedStatus: "",
      requestReason: "",
      sourceInputIds: [],
      revision: 1,
      continuations: 0,
      blockedAttempts: 0,
      blocker: "",
      reason: "",
      evidence: "",
      createdAt: "2026-11-11T12:00:00Z",
      updatedAt: "2026-11-11T12:00:00Z",
    };
    await page.routeWebSocket("**/events?*", () => {});
    await page.route("**/graphql", async (route) => {
      const { query } = route.request().postDataJSON();
      const data = /\bstatus\s*\{/.test(query)
        ? {
            status: {
              authenticated: true,
              needsSetup: false,
              githubConnected: false,
            },
          }
        : isTranscriptQuery(query)
          ? bootstrapData(
              query,
              {
                ...transcript,
                agent: selected,
                goal: childView ? null : goal,
                messages: [
                  {
                    ...transcript.messages[0],
                    id: "layout-message",
                    agentId: selected.id,
                    role: "assistant",
                    content: childView
                      ? "Kurzer Verlauf"
                      : [
                          "Kurzer Verlauf",
                          ...Array.from(
                            { length: 60 },
                            (_, index) => `Absatz ${index + 1}`,
                          ),
                        ].join("\n\n"),
                    wire: "",
                  },
                ],
                jobs: [],
                questions: [],
              },
              { agents: [...agents, selected] },
            )
          : { ...config, project, agents: [...agents, selected] };
      await route.fulfill({ json: { data } });
    });
    await page.goto(`/#/projects/${project.id}?agent=${selected.id}`);
    await expect(
      page.getByText("Kurzer Verlauf", { exact: true }),
    ).toBeVisible();
    if (childView) {
      const footer = page
        .locator("footer")
        .filter({ hasText: "Dieser Verlauf ist schreibgeschützt." });
      await expect(footer).toBeVisible();
      const box = (await footer.boundingBox())!;
      expect(Math.abs(box.y + box.height - 1000)).toBeLessThanOrEqual(2);
      await page.setViewportSize({ width: 390, height: 844 });
      await expect
        .poll(async () => {
          const current = (await footer.boundingBox())!;
          return Math.abs(current.y + current.height - 844);
        })
        .toBeLessThanOrEqual(2);
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth),
      ).toBeLessThanOrEqual(390);
    } else {
      const composer = page.getByRole("textbox", {
        name: "Aufgabe oder neue Instruktion",
      });
      await expect(composer).toBeVisible();
      const projectInput = (await composer.boundingBox())!;
      const header = page.getByRole("group", { name: "Agentensteuerung" });
      await expect(header).toHaveCSS("position", "fixed");
      await expect
        .poll(() => page.evaluate(() => window.scrollY))
        .toBeGreaterThan(100);
      const headerBeforeScroll = (await header.boundingBox())!;
      await page.mouse.move(900, 400);
      await page.mouse.wheel(0, -10000);
      await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(0);
      await page.mouse.wheel(0, -800);
      expect((await header.boundingBox())!.y).toBe(headerBeforeScroll.y);
      expect((await composer.boundingBox())!.y).toBeCloseTo(projectInput.y, 0);
      await page.getByRole("button", { name: "Projektaktionen" }).click();
      await page.getByRole("menuitem", { name: "Aktueller Stand" }).click();
      const controls = page.getByRole("region", { name: "Zielstatus" });
      await expect(controls).toBeVisible();
      await expect(controls).toContainText(goal.objective);
      await page.keyboard.press("Escape");
      await expect(
        page
          .locator("[data-transcript-item]")
          .filter({ hasText: goal.objective }),
      ).toHaveCount(0);

      await page.goto("/#/chats");
      const shortChat = page.getByRole("textbox", {
        name: "Nachricht",
        exact: true,
      });
      await expect(shortChat).toBeVisible();
      const shortChatInput = (await shortChat.boundingBox())!;
      expect(shortChatInput.width).toBeCloseTo(projectInput.width, 0);
      expect(shortChatInput.height).toBeCloseTo(projectInput.height, 0);
    }
  });
}

test("retry after a policy rejection focuses the composer for a new instruction", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await page.routeWebSocket("**/events?*", () => {});
  const mutations: { query: string; text?: string }[] = [];
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    if (/^\s*mutation\b/.test(query)) {
      mutations.push({ query, text: variables?.text });
      if (query.includes("submitInput(")) {
        await route.fulfill({
          json: { data: { submitInput: { ...variables, status: "active" } } },
        });
        return;
      }
    }
    const data = /\bstatus\s*\{/.test(query)
      ? { status: adminStatus }
      : isTranscriptQuery(query)
        ? bootstrapData(query, {
            ...transcript,
            agent: {
              ...agent,
              status: "error",
              error:
                "provider did not complete the response (cyber_policy): Content flagged. Automatic handover failed with provider HTTP 400 (context length exceeded)",
            },
          })
        : { ...config, project, agents };
    await route.fulfill({ json: { data } });
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);

  const history = page.getByRole("region", { name: "Agentenverlauf" });
  await expect(history.getByText(/cyber_policy/)).toBeVisible();
  await expect(
    history.getByText(/Automatic handover failed with provider HTTP 400/),
  ).toBeVisible();
  await expect(
    history.getByText(/Präzisiere in einer neuen Nachricht das Ziel/),
  ).toBeVisible();
  const composer = page.getByRole("textbox", {
    name: "Aufgabe oder neue Instruktion",
  });
  await composer.fill("Ungesendeter Entwurf");
  await history
    .getByRole("button", { name: "Erneut versuchen", exact: true })
    .click();
  await expect(composer).toBeFocused();
  await expect(composer).toHaveValue("Ungesendeter Entwurf");
  expect(mutations).toEqual([]);

  const clarification =
    "Bitte nur die vorhandene Dokumentation zusammenfassen.";
  await composer.fill(clarification);
  await page
    .getByRole("button", { name: "Nachricht senden", exact: true })
    .click();
  await expect
    .poll(() => mutations)
    .toEqual([
      { query: expect.stringContaining("submitInput("), text: clarification },
    ]);
});

test("a read-only project shows the current thread and its running jobs without write controls", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  const viewer = { ...adminStatus.user, id: "reader", role: "user" };
  const shared = {
    ...project,
    ownerId: "initial-admin",
    readOnlyMemberIds: [viewer.id],
  };
  const running = { ...agent, status: "running" };
  await page.routeWebSocket("**/events?*", () => {});
  await page.route("**/graphql", async (route) => {
    const { query } = route.request().postDataJSON();
    const data = /\bstatus\s*\{/.test(query)
      ? { status: { ...adminStatus, user: viewer } }
      : isTranscriptQuery(query)
        ? bootstrapData(
            query,
            {
              ...transcript,
              agent: running,
              jobs: [
                {
                  id: "running-job",
                  agentId: agent.id,
                  command: "Read-only job",
                  status: "running",
                },
              ],
            },
            { project: shared, agents: [running] },
          )
        : { ...config, project: shared, agents: [running], projects: [shared] };
    await route.fulfill({ json: { data } });
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);

  await expect(page.getByText("Projekt · Schreibgeschützt")).toBeVisible();
  await expect(
    page.getByRole("link", { name: agent.name, exact: true }).last(),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Ausgabe öffnen: Read-only job" }),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Job beenden: Read-only job" }),
  ).toHaveCount(0);
  await expect(
    page.getByRole("textbox", { name: "Aufgabe oder neue Instruktion" }),
  ).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "Stoppen", exact: true }),
  ).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "Neue Unterhaltung", exact: true }),
  ).toBeDisabled();
  await expect(
    page.getByRole("button", {
      name: `Aktionen für ${agent.name}`,
      exact: true,
    }),
  ).toHaveCount(0);
});
