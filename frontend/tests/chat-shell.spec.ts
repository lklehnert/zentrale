import { expect, test } from "@playwright/test";
import { installPushFixture } from "./fixtures/push-fixture";
import {
  bootstrapData,
  isTranscriptQuery,
  selectedAgentId,
} from "./fixtures/bootstrap-data";
import { mkdir } from "node:fs/promises";

import {
  adminStatus,
  agent,
  agents,
  config,
  project,
  transcript,
} from "./fixtures/visual-data";

test("the command palette ranks results and supports keyboard navigation", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  const projects = [
    { ...project, id: "alpha", name: "Alpha Beta" },
    { ...project, id: "beta", name: "Beta Übergabe" },
  ];
  const resolve = (query: string) =>
    query.includes("status{")
      ? { status: adminStatus }
      : bootstrapData(query, { ...config, projects });
  await installPushFixture(page, resolve);
  await page.route("**/graphql", (route) =>
    route.fulfill({
      json: { data: resolve(route.request().postDataJSON().query) },
    }),
  );
  await page.goto("/#/chats");
  const trigger = page.getByRole("button", { name: "Befehlspalette" });
  await trigger.click();
  const palette = page.getByRole("dialog", { name: "Befehlspalette" });
  const search = palette.getByRole("textbox", {
    name: "Aktionen, Projekte und Unterhaltungen suchen",
  });
  const results = palette.getByRole("listbox", { name: "Befehle" });
  await expect(search).toBeFocused();
  await expect(results.getByRole("group", { name: "Aktionen" })).toBeVisible();
  await expect(results.getByRole("group", { name: "Projekte" })).toBeVisible();

  await search.fill("beta");
  await expect(results.getByRole("option")).toHaveText([
    /Beta Übergabe/,
    /Alpha Beta/,
  ]);
  await search.fill("beta ubergabe");
  await expect(results.getByRole("option")).toHaveCount(1);
  await search.fill("zzzzzz");
  await expect(palette.getByText("Keine Treffer")).toBeVisible();
  await search.press("Escape");
  await expect(palette).toBeHidden();
  await expect(trigger).toBeFocused();

  await page.keyboard.press("Control+k");
  await search.pressSequentially("beta");
  await expect(results.getByRole("option").first()).toHaveAttribute(
    "data-focused",
    "true",
  );
  await search.press("ArrowDown");
  await expect(results.getByRole("option").last()).toHaveAttribute(
    "data-focused",
    "true",
  );
  await search.press("Enter");
  await expect(page).toHaveURL(/#\/projects\/alpha$/);
  await expect(palette).toBeHidden();
});

test("the palette finds older chats across projects and opens the two creation flows", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  const secondProject = { ...project, id: "documentation", name: "Technik" };
  const shortChat = {
    id: "older-chat",
    name: "Spesenabrechnung Dezember",
    projectId: "",
    projectName: "",
  };
  const projectChat = {
    id: "migration-agent",
    name: "Übergabe vorbereiten",
    projectId: secondProject.id,
    projectName: secondProject.name,
  };
  const conversationDirectory = [
    projectChat,
    ...Array.from({ length: 10 }, (_, index) => ({
      ...shortChat,
      id: `recent-${index}`,
      name: `Unterhaltung ${index}`,
    })),
    shortChat,
  ];
  const resolve = (query: string, variables: Record<string, unknown> = {}) => {
    if (query.includes("status{")) return { status: adminStatus };
    const current =
      selectedAgentId(variables) === shortChat.id ? shortChat : projectChat;
    return bootstrapData(
      query,
      {
        ...config,
        ...transcript,
        agent: { ...agent, ...current },
        projects: [project, secondProject],
        conversationDirectory,
        shortChat,
      },
      { project: secondProject, agents: [{ ...agent, ...projectChat }] },
    );
  };
  await installPushFixture(page, resolve);
  await page.route("**/graphql", (route) => {
    const { query, variables } = route.request().postDataJSON();
    return route.fulfill({ json: { data: resolve(query, variables) } });
  });
  await page.goto("/#/chats");
  const palette = page.getByRole("dialog", { name: "Befehlspalette" });
  const search = palette.getByRole("textbox");
  const openPalette = async () => {
    await page.keyboard.press("Control+k");
    await expect(search).toBeFocused();
  };

  await page.getByRole("button", { name: "Befehlspalette" }).click();
  await expect(
    palette.getByRole("option", { name: /Neuer Agent/ }),
  ).toBeVisible();
  await expect(
    palette.getByRole("option", { name: /Neue Unterhaltung/ }),
  ).toBeVisible();
  await expect(
    palette.getByRole("group", { name: "Unterhaltungen" }),
  ).toBeVisible();
  await expect(
    palette.getByRole("option", { name: /Spesenabrechnung/ }),
  ).toHaveCount(0);
  await search.fill("Spesenabrechnung");
  const shortResult = palette.getByRole("option", { name: /Spesenabrechnung/ });
  await expect(shortResult).toContainText("Regulärer Chat");
  await shortResult.click();
  await expect(page).toHaveURL(/#\/chats\/older-chat$/);

  await openPalette();
  await search.fill("technik ubergabe");
  const projectResult = palette.getByRole("option", {
    name: /Übergabe vorbereiten/,
  });
  await expect(projectResult).toContainText("Technik");
  await projectResult.click();
  await expect(page).toHaveURL(
    /#\/projects\/documentation\?agent=migration-agent$/,
  );

  await openPalette();
  await search.fill("neuer agent");
  await search.press("Enter");
  const creation = page.getByRole("dialog", { name: "Neuer Agent" });
  await expect(
    creation
      .getByRole("combobox", { name: /Arbeitsverzeichnis/ })
      .locator("option:checked"),
  ).toContainText("Technik");
  await page.keyboard.press("Escape");
  await expect(creation).toBeHidden();

  await openPalette();
  await search.fill("neue unterhaltung");
  await search.press("Enter");
  await expect(page).toHaveURL(/#\/chats$/);
  await expect(
    page.getByRole("textbox", { name: "Nachricht", exact: true }),
  ).toBeFocused();
});

test("the app opens a blank short chat without replacing a saved draft", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  let chatsCreated = 0;
  const resolve = (query: string) => {
    if (query.includes("status{")) return { status: adminStatus };
    if (query.includes("createConversation(")) chatsCreated++;
    return config;
  };
  await installPushFixture(page, resolve);
  await page.route("**/graphql", (route) =>
    route.fulfill({
      json: { data: resolve(route.request().postDataJSON().query) },
    }),
  );
  const input = page.getByRole("textbox", { name: "Nachricht", exact: true });

  await page.goto("/#/chats");
  await input.fill("Gespeicherter Entwurf");

  await page.goto("/");
  await expect(
    page.getByRole("heading", { name: "Neue Unterhaltung", exact: true }),
  ).toBeVisible();
  await expect(input).toHaveValue("");
  await expect(input).toBeFocused();
  await input.fill("Text auf der Startseite");
  await page.reload();
  await expect(input).toHaveValue("");

  await page.goto("/#/chats");
  await expect(input).toHaveValue("Gespeicherter Entwurf");
  expect(chatsCreated).toBe(0);
});

for (const mobile of [false, true]) {
  test(`chat navigation preserves drafts and creates conversations without a naming form: ${mobile ? "mobile" : "desktop"}`, async ({
    page,
  }) => {
    page.setDefaultTimeout(10000);
    await page.setViewportSize({ width: mobile ? 390 : 1440, height: 900 });
    await page.addInitScript(() => {
      localStorage.setItem("zentrale-locale", "de");
      localStorage.setItem("zentrale-theme", "light");
    });
    const sessions = agents.map((item) => ({ ...item }));
    const created = {
      ...agent,
      id: "conversation-new",
      name: "Neue Unterhaltung",
      machineId: "",
      status: "idle",
    };
    let creations = 0;
    let renames = 0;
    const resolve = async (
      query: string,
      variables: Record<string, any> = {},
    ) => {
      const send = (data: unknown) =>
        bootstrapData(query, data, { agents: sessions });
      if (query.includes("createConversation(")) {
        creations++;

        expect(variables.workspaceId).toBe(project.id);
        expect(variables.name).toBe("Neue Unterhaltung");
        expect(variables.githubUrl).toBeUndefined();

        sessions.push(created);

        return send({ createConversation: created });
      }

      if (query.includes("renameAgent(")) {
        renames++;
        const session = sessions.find((item) => item.id === variables.agentId)!;
        session.name = variables.name.trim();

        return send({ renameAgent: true });
      }

      if (query.includes("status{")) {
        return send({
          status: {
            needsSetup: false,
            authenticated: true,
            githubConnected: false,
          },
        });
      }

      if (isTranscriptQuery(query)) {
        const current =
          sessions.find((item) => item.id === selectedAgentId(variables)) ??
          agent;
        return send({
          ...transcript,
          agent: current,
          messages: current.id === created.id ? [] : transcript.messages,
          questions: [],
          jobs: [],
        });
      }

      if (query.includes("agents:conversations(workspaceId:")) {
        return send({ project, agents: sessions });
      }

      if (query.includes("activeProjectIds")) {
        return { activeProjectIds: [project.id] };
      }

      return send(config);
    };
    const push = await installPushFixture(page, resolve);
    await page.route("**/graphql", async (route) => {
      const { query, variables = {} } = route.request().postDataJSON();
      const data = await resolve(query, variables);
      if (query.trimStart().startsWith("mutation")) await push.push();
      await route.fulfill({ json: { data } });
    });
    await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
    const input = page.getByRole("textbox", {
      name: "Aufgabe oder neue Instruktion",
    });
    await input.fill("Entwurf der ersten Unterhaltung");
    if (!mobile) {
      await page
        .getByRole("button", { name: "Seitenleiste schließen", exact: true })
        .click();
      const open = page.getByRole("button", {
        name: "Seitenleiste öffnen",
        exact: true,
      });

      await expect(open).toBeFocused();
      await expect(
        page.getByRole("tablist", { name: "Bereiche", exact: true }),
      ).toBeVisible();
      await expect(page.getByRole("tabpanel")).toHaveCount(0);

      await page.reload();

      await expect(open).toBeVisible();
      await expect(input).toHaveValue("Entwurf der ersten Unterhaltung");

      await open.click();

      await expect(
        page.getByRole("button", {
          name: "Seitenleiste schließen",
          exact: true,
        }),
      ).toBeFocused();
    }

    const openNavigation = async () => {
      if (mobile)
        await page
          .getByRole("button", { name: "Menü öffnen", exact: true })
          .click();
    };
    await openNavigation();
    if (mobile) {
      await page
        .getByRole("button", { name: "Menü schließen", exact: true })
        .click();

      await expect(page.locator('[data-slot="drawer-dialog"]')).toHaveCount(0);
      await expect(
        page.getByRole("button", { name: "Menü öffnen", exact: true }),
      ).toBeFocused();
    }

    await openNavigation();
    const navigationWave = page
      .getByRole("navigation", { name: "Hauptnavigation", exact: true })
      .locator(".project-name-working")
      .first();
    await expect(navigationWave).toHaveCSS(
      "animation-name",
      "project-name-wave",
    );
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect(navigationWave).toHaveCSS("animation-name", "none");
    await page.emulateMedia({ reducedMotion: "no-preference" });
    if (mobile) {
      await page
        .getByRole("button", { name: "Menü schließen", exact: true })
        .click();
    }

    await openNavigation();
    await page
      .getByRole("button", {
        name: "Neuer Agent",
        exact: true,
      })
      .click();

    await page
      .getByRole("dialog", { name: "Neuer Agent" })
      .getByRole("button", { name: "Unterhaltung starten", exact: true })
      .click();
    await expect(page).toHaveURL(/agent=conversation-new/);
    await expect(input).toHaveValue("");
    await expect(input).toBeFocused();
    expect(creations).toBe(1);
    await expect(
      page.getByRole("heading", { name: "Woran möchtest du arbeiten?" }),
    ).toBeVisible();

    await input.fill("Zweiter Entwurf");
    await openNavigation();
    await page
      .getByRole("button", {
        name: "Aktionen für Neue Unterhaltung",
        exact: true,
      })
      .click();
    await page
      .getByRole("menuitem", { name: "Umbenennen", exact: true })
      .click();
    const rename = page.getByRole("dialog", {
      name: "Unterhaltung umbenennen",
      exact: true,
    });
    await rename
      .getByLabel("Name", { exact: true })
      .fill("Mein nächster Schritt");
    await rename
      .getByRole("button", { name: "Speichern", exact: true })
      .click();

    await expect(rename).toHaveCount(0);
    expect(renames).toBe(1);
    if (mobile) {
      await page
        .getByRole("button", { name: "Menü schließen", exact: true })
        .click();
    }

    await expect(
      page.getByRole("button", {
        name: "Agent wechseln: Mein nächster Schritt",
      }),
    ).toBeVisible();
    await expect(input).toHaveValue("Zweiter Entwurf");

    await openNavigation();
    await page
      .getByRole("button", { name: "Einstellungen öffnen", exact: true })
      .click();
    await page
      .getByRole("menuitem", { name: "Darstellung und Sprache", exact: true })
      .click();
    const appearance = page.getByRole("dialog", {
      name: "Darstellung und Sprache",
    });

    await expect(appearance).toBeVisible();

    await page.keyboard.press("Escape");

    await expect(appearance).toHaveCount(0);
    await expect(
      page.getByRole("button", {
        name: mobile ? "Menü öffnen" : "Einstellungen öffnen",
        exact: true,
      }),
    ).toBeFocused();
    await expect(input).toHaveValue("Zweiter Entwurf");

    await openNavigation();
    await page
      .getByRole("navigation", {
        name: "Projekte und Unterhaltungen",
        exact: true,
      })
      .getByRole("link", { name: agent.name, exact: true })
      .click();

    await expect(input).toHaveValue("Entwurf der ersten Unterhaltung");

    await page.goBack();

    await expect(input).toHaveValue("Zweiter Entwurf");
    await expect(page.locator('[data-slot="drawer-dialog"]')).toHaveCount(0);

    await mkdir("artifacts/ui", { recursive: true });
    await page.screenshot({
      path: `artifacts/ui/chat-shell-${mobile ? "mobile" : "desktop"}.png`,
      animations: "disabled",
    });

    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth > innerWidth,
      ),
    ).toBe(false);
  });
}

test("the sidebar preserves the GitHub source on retry and shows it after reload", async ({
  page,
}) => {
  page.setDefaultTimeout(10000);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.addInitScript(() => {
    localStorage.setItem("zentrale-locale", "de");
    localStorage.setItem("zentrale-theme", "light");
  });
  const secondProject = { ...project, id: "second", name: "Zweites Projekt" };
  const source = {
    url: "https://github.com/example/widgets/issues/42",
    title: "Widgets do not load on startup",
    description: "<script>Untrusted issue description</script>",
  };
  const created = {
    ...agent,
    id: "created",
    projectId: secondProject.id,
    name: "Neue Unterhaltung",
    taskSources: [source],
  };
  let attempts = 0;
  const resolve = async (
    query: string,
    variables: Record<string, any> = {},
  ) => {
    const send = (data: unknown) =>
      bootstrapData(query, data, {
        project: secondProject,
        agents: [created],
      });
    if (query.includes("createConversation(")) {
      attempts++;

      expect(variables.workspaceId).toBe(secondProject.id);
      expect(variables.githubUrl).toBe(source.url);

      if (attempts === 1) {
        throw new Error(
          "Die Unterhaltung konnte nicht gespeichert werden. Erneut versuchen.",
        );
      }

      return send({ createConversation: created });
    }

    if (query.includes("status{")) {
      return send({ status: { needsSetup: false, authenticated: true } });
    }

    if (isTranscriptQuery(query)) {
      return send({
        ...transcript,
        agent: created,
        messages: [],
        recentMessages: [],
        questions: [],
        jobs: [],
      });
    }

    if (query.includes("agents:conversations(workspaceId:")) {
      return send({ project: secondProject, agents: [created] });
    }

    return send({ ...config, projects: [project, secondProject] });
  };
  const push = await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    const { query, variables = {} } = route.request().postDataJSON();
    try {
      const data = await resolve(query, variables);
      if (query.trimStart().startsWith("mutation")) await push.push();
      await route.fulfill({ json: { data } });
    } catch (error) {
      await route.fulfill({
        json: { errors: [{ message: (error as Error).message }] },
      });
    }
  });
  await page.goto(`/#/projects/${secondProject.id}`);
  await page.getByRole("button", { name: "Neuer Agent", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Neuer Agent" });
  const input = dialog.getByRole("textbox", { name: "GitHub-Link (optional)" });
  await input.fill(source.url);
  expect(attempts).toBe(0);

  const submit = dialog.getByRole("button", {
    name: "Unterhaltung starten",
    exact: true,
  });
  await submit.click();
  await expect(dialog.getByRole("alert")).toContainText(
    "Die Unterhaltung konnte nicht gespeichert werden.",
  );
  await expect(
    dialog
      .getByRole("combobox", { name: /Arbeitsverzeichnis/ })
      .locator("option:checked"),
  ).toContainText(secondProject.name);

  await expect(input).toHaveValue(source.url);
  await mkdir("artifacts/ui", { recursive: true });
  await page.screenshot({
    path: "artifacts/ui/chat-project-creation-error.png",
  });
  await submit.click();

  await expect(page).toHaveURL(/projects\/second\?agent=created/);
  await expect(dialog).toHaveCount(0);
  await expect(
    page.getByRole("textbox", { name: "Aufgabe oder neue Instruktion" }),
  ).toBeFocused();
  expect(attempts).toBe(2);

  const card = page.getByRole("region", { name: "GitHub-Quelle" });
  await expect(card).toContainText("Externer Kontext · keine Freigabe");
  await expect(card.getByRole("link", { name: source.title })).toHaveAttribute(
    "href",
    source.url,
  );
  await expect(
    card.getByText(source.description, { exact: true }),
  ).toBeVisible();
  await page.reload();
  await expect(
    card.getByText(source.description, { exact: true }),
  ).toBeVisible();
});

test("the command palette opens the diff review and sends one batch of line feedback", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  const patch = {
    id: "patch-1",
    path: "settings.txt",
    patch: "@@ -1 +1 @@\n-disabled\n+enabled\n",
    added: 1,
    removed: 1,
    kind: "modified",
    truncated: false,
  };
  const configPatch = {
    ...patch,
    id: "patch-2",
    path: "src/config.ts",
    patch: "@@ -5 +5 @@\n-const enabled = false;\n+const enabled = true;\n",
  };
  const extraPatch = { ...patch, id: "patch-3", path: "src/extra.ts" };
  const stalePath = "temporary.py";
  const secondary = Array.from({ length: 10 }, (_, i) => ({
    ...patch,
    path: "tools/tool" + i + ".py",
    repository: "tools",
    id: "tools-" + i,
  }));
  const gitReads: string[] = [];
  const sent: Array<{ id: string; text: string }> = [];
  const gitActions: Array<Record<string, string>> = [];
  let committed = false;
  let stalePresent = true;
  let rejectReview = true;
  const resolve = (query: string, variables: Record<string, string> = {}) => {
    if (query.includes("status{")) return { status: adminStatus };
    if (query.includes("submitInput(")) {
      sent.push({ id: variables.id, text: variables.text });
      if (rejectReview) return undefined;
      return { submitInput: { ...variables, status: "queued" } };
    }
    if (isTranscriptQuery(query)) {
      return bootstrapData(query, transcript);
    }
    return bootstrapData(query, config);
  };
  await installPushFixture(page, resolve);
  await page.route(`**/workspace-changes/${agent.id}*`, async (route) => {
    const request = route.request();
    if (request.method() === "POST") {
      const body = request.postDataJSON();
      gitActions.push(body);
      if (body.action === "commit") committed = true;
    }
    const path = new URL(request.url()).searchParams.get("path");
    if (request.method() === "GET") gitReads.push(path ?? "");
    if (path === stalePath) stalePresent = false;
    const patches = [patch, configPatch, extraPatch];
    const changedFiles = stalePresent
      ? [...patches, { path: stalePath, added: 5, removed: 0 }]
      : patches;
    await route.fulfill({
      json: {
        files: committed
          ? []
          : [
              ...changedFiles.map(({ path, added, removed }) => ({
                path,
                status: " M",
                repository: ".",
                stats: { added, removed },
              })),
              ...secondary,
            ],
        repositories: [
          {
            path: ".",
            branch: "main",
            revision: committed ? "b".repeat(64) : "a".repeat(64),
            pushTarget: "origin/main",
            canPush: true,
          },
          {
            path: "tools",
            branch: "feature",
            revision: "c".repeat(64),
            canPush: false,
          },
        ],
        truncated: false,
        diff: patches.find((file) => file.path === path) ?? null,
        diffs: !path && !committed ? [patch, configPatch, ...secondary] : [],
      },
    });
  });
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    const data = resolve(query, variables);
    await route.fulfill({
      json: data ? { data } : { errors: [{ message: "Review not accepted" }] },
    });
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  await page
    .getByRole("button", { name: "Projektaktionen", exact: true })
    .click();
  await page
    .getByRole("menuitem", { name: "Aktueller Stand", exact: true })
    .click();
  const latestResult = page.getByRole("button", { name: "Letztes Ergebnis" });
  await expect(latestResult).toBeVisible();
  await latestResult.click();
  await expect(page.locator('[id^="recap-message-"]:focus')).toHaveCount(1);

  await page.keyboard.press("Control+k");
  const search = page.getByRole("textbox", {
    name: "Aktionen, Projekte und Unterhaltungen suchen",
  });
  await search.fill("Änderungen");
  await search.press("Enter");
  const review = page.getByRole("dialog", { name: "Änderungen" });
  const files = review.getByRole("listbox", { name: "Dateien" });
  await expect(files.getByRole("option")).toHaveCount(4);
  const viewport = page.viewportSize()!;
  const modal = (await review.boundingBox())!;
  expect([
    modal.x,
    modal.y,
    viewport.width - modal.x - modal.width,
    viewport.height - modal.y - modal.height,
  ]).toEqual([8, 8, 8, 8]);
  await expect(
    review.getByRole("button", { name: "Neue Zeile 1" }),
  ).toBeVisible();
  await files.getByRole("option", { name: "src/config.ts" }).click();
  await expect(
    review.getByRole("heading", { name: "src/config.ts" }),
  ).toBeVisible();
  await expect(
    review.getByRole("button", { name: "Neue Zeile 5" }),
  ).toBeVisible();
  expect(gitReads).toEqual([""]);
  const extra = files.getByRole("option", { name: "src/extra.ts" });
  await expect(extra.getByText("TS", { exact: true })).toBeVisible();
  await expect(extra).toContainText(/\+1\s*−1/);
  await extra.click();
  const extraDiff = review.getByRole("region", {
    name: "Dateiänderungen: src/extra.ts",
  });
  await expect(extraDiff).toBeVisible();
  await files.getByRole("option", { name: "settings.txt" }).click();
  await extra.click();
  await expect(extraDiff).toBeVisible();
  expect(gitReads).toEqual(["", "src/extra.ts"]);
  const stale = files.getByRole("option", { name: stalePath });
  await expect(stale.getByText("Py", { exact: true })).toBeVisible();
  await expect(stale).toContainText(/\+5\s*−0/);
  await stale.click();
  await expect(stale).toHaveCount(0);
  await expect(
    review.getByRole("heading", { name: "settings.txt" }),
  ).toBeVisible();
  expect(gitReads).toEqual(["", "src/extra.ts", stalePath, ""]);
  await files.getByRole("option", { name: "settings.txt" }).click();
  for (const [line, text] of [
    ["Alte Zeile 1", "Warum entfällt der alte Wert?"],
    ["Neue Zeile 1", "Bitte einen Test ergänzen."],
  ]) {
    await review.getByRole("button", { name: line }).click();
    await review.getByPlaceholder("Zeile kommentieren …").fill(text);
    await review.getByRole("button", { name: "Kommentar hinzufügen" }).click();
  }
  await review
    .getByRole("button", { name: "Review als Nachricht senden" })
    .click();
  await expect.poll(() => sent.length).toBe(1);
  expect(sent[0].text).toContain('"settings.txt" old:1 · diff patch-1');
  expect(sent[0].text).toContain('"settings.txt" new:1 · diff patch-1');
  await expect(review).not.toBeVisible();
  const retry = page.getByRole("button", { name: "Nachricht erneut senden" });
  await expect(retry).toBeVisible();
  rejectReview = false;
  await retry.click();
  await expect.poll(() => sent.length).toBe(2);
  expect(sent[1]).toEqual(sent[0]);

  const reviewShortcut = page.getByRole("button", {
    name: "Änderungen",
    exact: true,
  });
  await expect(reviewShortcut).toHaveText("");
  await expect(reviewShortcut.locator("svg")).toHaveCount(1);
  await reviewShortcut.click();
  const repo = review.getByRole("combobox", { name: "Repository" });
  await repo.selectOption("tools");
  await page.setViewportSize({ width: 390, height: 812 });
  await review.getByRole("button", { name: "Dateiliste" }).click();
  const filter = review.getByRole("searchbox", { name: "Dateien filtern" });
  await filter.fill("tool8");
  await expect(files.getByRole("option")).toHaveCount(1);
  await filter.press("ArrowDown");
  await expect(files.getByRole("option")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(
    review.getByRole("heading", { name: "tools/tool8.py" }),
  ).toBeVisible();
  expect(
    await review.evaluate((el) => el.scrollWidth - el.clientWidth),
  ).toBeLessThanOrEqual(1);
  await review.getByLabel("Commit-Nachricht").fill("Separate draft");
  await repo.selectOption(".");
  await expect(review.getByLabel("Commit-Nachricht")).toHaveValue("");
  await page.setViewportSize(viewport);
  await review
    .getByRole("textbox", { name: "Commit-Nachricht" })
    .fill("Save reviewed changes");
  await review
    .getByRole("button", { name: "Alle Änderungen committen" })
    .click();
  await expect(
    review.getByText("Keine Git-Änderungen im Arbeitsbaum."),
  ).toBeVisible();
  await review.getByRole("button", { name: "origin/main pushen" }).click();
  await expect(review.getByText("Push abgeschlossen.")).toBeVisible();
  expect(gitActions).toEqual([
    {
      action: "commit",
      repository: ".",
      revision: "a".repeat(64),
      message: "Save reviewed changes",
    },
    { action: "push", repository: ".", revision: "b".repeat(64), message: "" },
  ]);
});
