import { expect, test } from "@playwright/test";
import {
  adminStatus,
  agent,
  agents,
  config,
  models as catalogModels,
  project,
  transcript,
} from "./fixtures/visual-data";
import { installPushFixture } from "./fixtures/push-fixture";
import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";

test("personal standards can use a private model without global releases", async ({
  page,
}) => {
  const empty = { providerId: "", modelId: "", reasoningLevel: "" };
  const model = {
    ...catalogModels[0],
    id: "moat-model",
    name: "MOAT model",
    providerId: "moat-account",
    reasoningLevels: ["low", "medium", "high"],
  };
  let defaults = { main: empty, approver: empty };
  const resolve = (query: string, variables: Record<string, any> = {}) => {
    if (query.includes("status{")) return { status: adminStatus };
    if (query.includes("modelPresetPolicy{")) {
      expect(variables.personal).toBe(true);
      return {
        modelPresetPolicy: {
          configured: false,
          presets: [],
          defaults: { main: empty, approver: empty },
        },
        personalModelDefaults: defaults,
        modelProviders: [
          { id: model.providerId, name: "Command Code MOAT", personal: true },
        ],
      };
    }
    if (
      query.includes("models(providerId:") ||
      query.includes("model(providerId:")
    ) {
      expect(variables.providerId).toBe(model.providerId);
      return { models: [model], model };
    }
    if (query.includes("setPersonalModelDefaults(")) {
      expect(variables).not.toHaveProperty("scope");
      defaults = variables.defaults;
      return { setPersonalModelDefaults: true };
    }
    return config;
  };
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  const push = await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    await route.fulfill({ json: { data: resolve(query, variables) } });
    if (query.includes("setPersonalModelDefaults(")) await push.push();
  });

  await page.goto("/#/settings/models");
  const personal = "Persönliche Modellstandards";
  await page.getByRole("button", { name: personal }).click();
  const chatSettings = page.getByRole("dialog", { name: personal });
  const select = chatSettings.getByRole("button", {
    name: "Persönliches Modell",
  });
  const roles = [
    { label: "Standardmodell", shown: "high", choose: "low" },
    { label: "Auto-Approver", shown: "low", choose: "high" },
  ];
  for (const [index, role] of roles.entries()) {
    await select.nth(index).click();
    const chooser = page.getByRole("dialog", { name: role.label, exact: true });
    await expect(
      chooser.getByRole("option", { name: /MOAT model/ }),
    ).toHaveCount(1);
    await chooser.getByRole("listbox").selectOption({ index: 0 });
    await chooser.getByRole("button", { name: "Weiter" }).click();
    const thinking = chooser.getByRole("combobox", { name: /Denkintensität/ });
    await expect(thinking.locator("option:checked")).toHaveText(role.shown);
    await thinking.selectOption({ label: role.choose });
    await chooser.getByRole("button", { name: "Auswahl übernehmen" }).click();
  }
  await chatSettings
    .getByRole("button", { name: "Speichern", exact: true })
    .click();
  await expect
    .poll(() => defaults)
    .toEqual({
      main: {
        providerId: model.providerId,
        modelId: model.id,
        reasoningLevel: "low",
      },
      approver: {
        providerId: model.providerId,
        modelId: model.id,
        reasoningLevel: "high",
      },
    });
});

test("a shared project's private model is selectable alongside released presets", async ({
  page,
}) => {
  const sharedProject = { ...project, ownerId: "project-owner" };
  const globalChoice = {
    providerId: "global-provider",
    modelId: "global-model",
    reasoningLevel: "high",
  };
  const privateModel = {
    ...catalogModels[0],
    id: "shared-private-model",
    name: "Private project model",
    providerId: "private-provider",
    reasoningLevels: ["low", "high"],
  };
  const catalog = [
    privateModel,
    ...Array.from({ length: 28 }, (_, index) => ({
      ...privateModel,
      id: `catalog-${index}`,
      name: `Catalog model ${index}`,
    })),
  ];
  const modelProviders = [
    { id: globalChoice.providerId, name: "Global", personal: false },
    { id: privateModel.providerId, name: "Private account", personal: true },
  ];
  let main = globalChoice;
  const resolve = (query: string, variables: Record<string, any> = {}) => {
    if (query.includes("status{")) return { status: adminStatus };
    if (query.includes("conversationModels(")) {
      expect(variables.projectId).toBe(project.id);
      return {
        conversationModels: { main, approver: globalChoice },
        conversationModelPresets: [
          {
            ...globalChoice,
            displayName: "Global model",
            providerName: "Global",
          },
        ],
        modelProviders,
      };
    }
    if (
      query.includes("models(providerId:") ||
      query.includes("model(providerId:")
    ) {
      expect(variables.projectId).toBe(project.id);
      expect(variables.providerId).toBe(privateModel.providerId);
      return {
        models: catalog.filter((model) =>
          model.name
            .toLowerCase()
            .includes(String(variables.search ?? "").toLowerCase()),
        ),
        model: privateModel,
      };
    }
    if (query.includes("setConversationModel(")) {
      main = variables.choice;
      return { setConversationModel: true };
    }
    if (isTranscriptQuery(query)) {
      return bootstrapData(
        query,
        { ...transcript, agent: { ...agent, ...main } },
        { project: sharedProject, agents },
      );
    }
    return config;
  };
  const push = await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    await route.fulfill({ json: { data: resolve(query, variables) } });
    if (query.includes("setConversationModel(")) await push.push();
  });
  await page.setViewportSize({ width: 390, height: 720 });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  await page
    .getByRole("button", { name: "Projektaktionen", exact: true })
    .click();
  await page
    .getByRole("menuitem", { name: "Modelle ändern", exact: true })
    .click();
  const dialog = page.getByRole("dialog", {
    name: "Modelle der Unterhaltung",
    exact: true,
  });
  const panel = page.getByRole("dialog");
  const next = panel.getByRole("button", { name: "Weiter", exact: true });
  const filter = panel.getByRole("textbox", { name: "Modelle suchen" });
  await filter.fill("Private account");
  await next.click();
  const list = panel.getByRole("listbox", {
    name: "Sprachmodelle",
    exact: true,
  });
  await expect(list.getByRole("option")).toHaveCount(catalog.length);
  await expect(next).toBeInViewport();
  await list.getByRole("option").last().scrollIntoViewIfNeeded();
  await expect(next).toBeInViewport();
  await filter.fill("Private project");
  await expect(list.getByRole("option")).toHaveCount(1);
  await expect(list.locator("option:checked")).toContainText(
    "Private project model",
  );
  await next.click();
  const apply = panel.getByRole("button", { name: "Übernehmen", exact: true });
  await expect(apply).toBeInViewport();
  await apply.click();
  await expect.poll(() => main.modelId).toBe(privateModel.id);
  await expect(
    dialog.getByRole("group", { name: "Aktives Modell" }),
  ).toContainText(privateModel.id);

  await filter.fill("Global model");
  await next.click();
  await apply.click();
  await expect.poll(() => main).toEqual(globalChoice);
});

test("the conversation menu sets reasoning and a same-provider Codex reviewer", async ({
  page,
}) => {
  const choices = {
    main: {
      providerId: "openai",
      modelId: "original",
      reasoningLevel: "xhigh",
    },
    approver: {
      providerId: "openai",
      modelId: "original",
      reasoningLevel: "medium",
    },
  };
  const providers = [
    { id: "openai", name: "OpenAI", connected: true, modelCount: 1 },
    { id: "other", name: "Weiterer Provider", connected: true, modelCount: 2 },
  ];
  const models = ["original", "new-reviewer", "new-main"].map((id) => ({
    ...catalogModels[0],
    id,
    name: id,
    providerId: id === "original" ? "openai" : "other",
    reasoningLevels: ["low", "medium", "high", "xhigh"],
  }));
  const submitted: unknown[] = [];
  const resolve = (query: string, variables: Record<string, any> = {}) => {
    if (query.includes("status{")) return { status: adminStatus };
    if (query.includes("conversationModels("))
      return { conversationModels: choices, modelProviders: providers };
    if (query.includes("setConversationModel(")) {
      expect(variables.agentId).toBe(agent.id);
      const role = variables.role as "main" | "approver";
      choices[role] = variables.choice;
      submitted.push({ role, ...variables.choice });
      return { setConversationModel: true };
    }
    if (query.includes("models(providerId:"))
      return {
        models: models.filter(
          (model) =>
            model.providerId === variables.providerId &&
            model.id.includes(variables.search || ""),
        ),
      };
    if (query.includes("model(providerId:"))
      return {
        model: models.find(
          (model) =>
            model.providerId === variables.providerId &&
            model.id === variables.modelId,
        ),
      };
    if (isTranscriptQuery(query))
      return bootstrapData(query, {
        ...transcript,
        agent: { ...agent, ...choices.main, status: "running" },
      });
    if (query.includes("agents:conversations(workspaceId:"))
      return { project, agents };
    return config;
  };
  const push = await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    await route.fulfill({ json: { data: resolve(query, variables) } });
    if (query.includes("setConversationModel(")) await push.push();
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  const open = async () => {
    await page
      .getByRole("button", { name: "Projektaktionen", exact: true })
      .click();
    await page
      .getByRole("menuitem", { name: "Modelle ändern", exact: true })
      .click();
  };
  await open();
  const dialog = page.getByRole("dialog", { name: "Modelle der Unterhaltung" });
  const panel = page.getByRole("dialog");
  const step = (name: string) =>
    panel.getByRole("button", { name, exact: true }).click();
  const search = panel.getByRole("textbox", { name: "Modelle suchen" });
  const active = dialog.getByRole("group", { name: "Aktives Modell" });
  await expect(active).toContainText("xhigh");
  await search.fill("Weiterer Provider");
  await step("Weiter");
  await expect(
    panel.getByRole("listbox", { name: "Sprachmodelle" }),
  ).toBeVisible();
  await search.fill("new-main");
  await expect(panel.locator("select option:checked")).toContainText(
    "new-main",
  );
  await step("Weiter");
  await panel.getByLabel("Stufe").selectOption({ label: "high" });
  await step("Übernehmen");
  await expect.poll(() => submitted.length).toBe(1);
  await expect(active).toContainText("new-main");
  await step("Codex-Prüfmodell");
  await expect(panel.getByRole("option", { name: /OpenAI/ })).toHaveCount(0);
  await search.fill("Weiterer Provider");
  await step("Weiter");
  await expect(
    panel.getByRole("listbox", { name: "Sprachmodelle" }),
  ).toBeVisible();
  await expect(panel.getByRole("option", { name: /original/ })).toHaveCount(0);
  await search.fill("new-reviewer");
  await expect(panel.locator("select option:checked")).toContainText(
    "new-reviewer",
  );
  await step("Weiter");
  await expect(panel.locator("select option:checked")).toHaveText("low");
  await step("Übernehmen");
  await expect.poll(() => submitted.length).toBe(2);
  expect(submitted).toEqual([
    {
      role: "main",
      providerId: "other",
      modelId: "new-main",
      reasoningLevel: "high",
    },
    {
      role: "approver",
      providerId: "other",
      modelId: "new-reviewer",
      reasoningLevel: "low",
    },
  ]);
  const activeReview = dialog.getByRole("group", {
    name: "Aktives Prüfmodell",
  });
  await expect(activeReview).toContainText("new-reviewer");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(page.getByText("Arbeitet …", { exact: true })).toBeVisible();
  await open();
  await expect(active).toContainText("high");
  await step("Codex-Prüfmodell");
  await expect(activeReview).toContainText("new-reviewer");
  await search.fill("wenig Denkaufwand");
  await step("Weiter");
  await step("Übernehmen");
  await expect(activeReview).toContainText("Gesprächsstandard");
  expect(submitted.at(-1)).toEqual({
    role: "approver",
    providerId: "",
    modelId: "",
    reasoningLevel: "",
  });
});

for (const known of [true, false]) {
  test(`conversation model presets persist reasoning defaults and allow switching reviewers (${known ? "known" : "unknown"} capabilities)`, async ({
    page,
  }) => {
    const choice = (modelId: string, reasoningLevel: string) => ({
      providerId: "openai",
      modelId,
      reasoningLevel,
    });
    const mainChoice = choice("gpt-5.4", known ? "high" : "");
    const reviewChoice = choice("codex-auto-review", known ? "low" : "");
    const empty = { providerId: "", modelId: "", reasoningLevel: "" };
    const unconfigured = {
      configured: false,
      presets: [],
      defaults: { main: empty, approver: empty },
    };
    let policy = unconfigured;
    const models = [mainChoice, reviewChoice].map(({ modelId }) => ({
      ...catalogModels[0],
      id: modelId,
      name: modelId,
      providerId: "openai",
      reasoningLevels: known ? ["low", "medium", "high", "xhigh"] : [],
    }));
    let saved = 0;
    await page.addInitScript(() =>
      localStorage.setItem("zentrale-locale", "de"),
    );
    await page.routeWebSocket("**/events?*", () => {});
    await page.route("**/graphql", async (route) => {
      const { query, variables = {} } = route.request().postDataJSON();
      const send = (data: unknown) => route.fulfill({ json: { data } });
      if (query.includes("status{")) return send({ status: adminStatus });
      if (query.includes("setModelPresetPolicy")) {
        expect(variables).not.toHaveProperty("scope");
        expect(variables.revision).toBe(saved);
        expect(variables.defaults).toEqual({
          main: mainChoice,
          approver: saved === 0 ? reviewChoice : mainChoice,
        });
        expect(variables.presets).toEqual([mainChoice, reviewChoice]);
        policy = {
          configured: true,
          presets: variables.presets,
          defaults: variables.defaults,
        };
        saved++;
        return send({ setModelPresetPolicy: true });
      }
      if (query.includes("modelPresetPolicy{"))
        return send({
          modelPresetPolicy: { ...policy, revision: saved },
          modelProviders: config.providers,
        });
      if (query.includes("models(providerId:")) return send({ models });
      if (query.includes("model(providerId:"))
        return send({
          model: models.find((model) => model.id === variables.modelId),
        });
      return send(config);
    });
    await page.goto("/#/admin-settings/models");
    const heading = "Modellfreigaben und Standards";
    const open = page.getByRole("button", { name: heading });
    await open.click();
    const settings = page.getByRole("dialog", { name: heading });
    const release = settings.getByRole("button", {
      name: "Modell freigeben",
    });
    const dialog = page.getByRole("dialog", { name: "Modell freigeben" });
    const thinking = dialog.getByRole("combobox", { name: /Denkintensität/ });

    // Editing the initial effort keeps the same release and selection.
    const choices = known
      ? [choice(mainChoice.modelId, "low"), mainChoice, reviewChoice]
      : [mainChoice, reviewChoice];
    for (const { modelId, reasoningLevel } of choices) {
      await release.click();
      const list = dialog.getByRole("listbox");
      const option = list.getByRole("option").filter({ hasText: modelId });
      await list.selectOption({ label: (await option.textContent())! });
      await dialog.getByRole("button", { name: "Weiter" }).click();
      await expect(thinking.locator("option:checked")).toHaveText(
        known ? "xhigh" : "Provider-Standard",
      );
      if (known) {
        await thinking.selectOption({ label: reasoningLevel });
      }
      await dialog.getByRole("button", { name: "Auswahl übernehmen" }).click();
      await expect(dialog).toHaveCount(0);
    }

    const main = settings.getByRole("combobox", {
      name: "Standardmodell",
    });
    const approver = settings.getByRole("combobox", {
      name: "Auto-Approver",
    });
    const save = settings.getByRole("button", { name: "Speichern" });
    await expect(main.getByRole("option")).toHaveCount(3);
    await main.selectOption({ index: 1 });
    for (const [index, choice] of [reviewChoice, mainChoice].entries()) {
      await approver.selectOption({ index: 2 - index });
      await save.click();
      await expect.poll(() => saved).toBe(index + 1);
      await page.reload();
      await open.click();
      await expect(main.locator("option:checked")).toContainText(
        mainChoice.modelId,
      );
      await expect(approver.locator("option:checked")).toContainText(
        choice.modelId,
      );
    }
    await settings.getByRole("button", { name: /Entfernen.*gpt-5/ }).click();
    await expect(main.getByRole("option")).toHaveCount(2);
    await expect(main.locator("option:checked")).toHaveText("Nicht festgelegt");
    await expect(approver.locator("option:checked")).toContainText(
      "wenig Denkaufwand",
    );
  });
}
