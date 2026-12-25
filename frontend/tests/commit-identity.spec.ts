import { expect, test } from "@playwright/test";

import { chooseContextAction } from "./fixtures/context-actions";
import { installPushFixture } from "./fixtures/push-fixture";
import { adminStatus, config } from "./fixtures/visual-data";

test("late identity reconciliation and save completion preserve newer drafts", async ({
  page,
}) => {
  let saved = { name: "Initial", email: "initial@example.test" };
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  const resolve = (q: string) =>
    q.includes("status{")
      ? { status: adminStatus }
      : { ...config, commitIdentity: saved };
  const push = await installPushFixture(page, resolve);
  let release!: () => void;
  const pending = new Promise<void>((r) => {
    release = r;
  });
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    if (query.includes("setCommitIdentity")) {
      await pending;
      saved = variables.input;
      return route.fulfill({ json: { data: { setCommitIdentity: true } } });
    }
    await route.fulfill({ json: { data: resolve(query) } });
  });
  await page.goto("/#/settings");
  await page
    .getByRole("region", { name: "Standard-Identität für Commits" })
    .getByRole("button", { name: "Bearbeiten" })
    .click();
  const dialog = page.getByRole("dialog");
  const name = dialog.getByLabel("Name für Commits");
  const email = dialog.getByLabel("E-Mail für Commits");
  await name.fill("  Team  ");
  saved = { ...saved, name: "Server" };
  await push.push();
  await expect(
    page.locator("#commit-identity-title").locator("../..").getByText("Server"),
  ).toHaveCount(1);
  await expect(name).toHaveValue("  Team  ");
  const save = dialog.getByRole("button", {
    name: "Commit-Identität speichern",
  });
  await save.click();
  await expect(save).toBeDisabled();
  // Simulate an autofill event between submit and the asynchronous acknowledgement.
  await email.evaluate((node: HTMLInputElement) => {
    node.value = "draft@example.test";
    node.dispatchEvent(new Event("input", { bubbles: true }));
  });
  release();
  await expect(save).toBeEnabled();
  await expect(email).toHaveValue("draft@example.test");
  await dialog.getByRole("button", { name: "Verwerfen" }).click();
  await expect(name).toHaveValue("Team");
  await expect(email).toHaveValue("initial@example.test");
  await expect(save).toBeDisabled();
  await push.push();
  await expect(dialog.getByRole("status")).toHaveCount(0);
});

test("commit identity settings preserve errors and project overrides can return to inheritance", async ({
  page,
}) => {
  await page.addInitScript(() => {
    localStorage.setItem("zentrale-locale", "de");
    localStorage.setItem("zentrale-theme", "light");
  });
  const query = async (
    query: string,
    variables: Record<string, unknown> = {},
  ) => {
    const response = await page.request.post("/graphql", {
      data: { query, variables },
    });
    const result = await response.json();

    expect(result.errors).toBeUndefined();

    return result.data;
  };
  const status = await query("query{status{needsSetup}}");
  if (status.status.needsSetup) {
    await query(
      'mutation{setup(password:"browser test password",commitIdentity:{name:"Initial Team",email:"initial@example.test"})}',
    );
  } else {
    await query('mutation{login(password:"browser test password")}');
  }

  await page.goto("/#/settings");
  const overview = page.getByRole("region", {
    name: "Standard-Identität für Commits",
    exact: true,
  });
  await expect(
    overview.getByLabel("Name für Commits", { exact: true }),
  ).toHaveCount(0);
  await overview
    .getByRole("button", { name: "Bearbeiten", exact: true })
    .click();
  const settings = page.getByRole("dialog", {
    name: "Standard-Identität für Commits",
    exact: true,
  });
  const name = settings.getByLabel("Name für Commits", { exact: true });
  const email = settings.getByLabel("E-Mail für Commits", { exact: true });
  await name.fill("Ungültiger <Name>");
  await email.fill("global@example.test");
  await settings
    .getByRole("button", { name: "Commit-Identität speichern", exact: true })
    .click();

  await expect(settings.getByText(/Einen Commit-Namen mit/)).toBeVisible();
  await expect(name).toBeFocused();
  await expect(email).toHaveValue("global@example.test");

  await name.fill("  Globales Projektteam  ");
  const savedIdentity = page.waitForResponse(
    (response) =>
      response.url().endsWith("/graphql") &&
      response.request().method() === "POST" &&
      response.request().postDataJSON().query.includes("setCommitIdentity"),
  );
  await settings
    .getByRole("button", { name: "Commit-Identität speichern", exact: true })
    .click();

  // Disabled also describes an in-flight save. Wait for the server's commit
  // acknowledgement before asserting persisted state or making the next edit.
  expect((await (await savedIdentity).json()).errors).toBeUndefined();
  await expect(name).toHaveValue("Globales Projektteam");

  await expect(
    settings.getByRole("button", {
      name: "Commit-Identität speichern",
      exact: true,
    }),
  ).toBeDisabled();
  expect(
    (await query("query{commitIdentity{name email}}")).commitIdentity,
  ).toEqual({ name: "Globales Projektteam", email: "global@example.test" });

  await name.fill("Nur ein Entwurf");
  await expect(name).toHaveValue("Nur ein Entwurf");

  await expect(settings.getByRole("status")).toHaveText(
    "Nicht gespeicherte Änderungen",
  );

  await settings
    .getByRole("button", { name: "Verwerfen", exact: true })
    .click();

  await expect(name).toHaveValue("Globales Projektteam");
  await expect(email).toHaveValue("global@example.test");
  await expect(settings.getByRole("status")).toHaveCount(0);
  expect(
    (await query("query{commitIdentity{name email}}")).commitIdentity,
  ).toEqual({ name: "Globales Projektteam", email: "global@example.test" });

  const { generateSSHKey: key } = await query("mutation{generateSSHKey{id}}");
  const { saveMachine: machine } = await query(
    "mutation($input:MachineInput!){saveMachine(input:$input){id}}",
    {
      input: {
        id: "commit-identity-machine",
        name: "Commit-Testmaschine",
        host: "127.0.0.1",
        port: 22,
        user: "test",
        keyId: key.id,
        sandbox: "none",
      },
    },
  );
  const projectId = "commit-identity-project";
  await query("mutation($input:ProjectInput!){saveProject(input:$input){id}}", {
    input: {
      id: projectId,
      name: "Projekt mit eigener Commit-Identität",
      directory: "/srv/commit-identity-test",
      machineIds: [machine.id],
      poolIds: [],
    },
  });
  await page.goto("/#/projects");
  const project = page.locator("section").filter({
    has: page.getByRole("link", {
      name: "Projekt mit eigener Commit-Identität",
      exact: true,
    }),
  });
  await chooseContextAction(page, project, "Bearbeiten");
  const dialog = page.getByRole("dialog");
  await dialog
    .getByLabel("Commit-Name (optional)", { exact: true })
    .fill("Projektteam");
  await dialog
    .getByLabel("Commit-E-Mail (optional)", { exact: true })
    .fill("project@example.test");
  await dialog.getByRole("button", { name: "Speichern", exact: true }).click();

  await expect(dialog).toHaveCount(0);

  const loadProject = async () =>
    (
      await query(
        "query($id:String!){project(id:$id){commitName commitEmail}}",
        { id: projectId },
      )
    ).project;

  expect(await loadProject()).toEqual({
    commitName: "Projektteam",
    commitEmail: "project@example.test",
  });

  await chooseContextAction(page, project, "Bearbeiten");
  await dialog.getByLabel("Commit-Name (optional)", { exact: true }).fill("");
  await dialog.getByLabel("Commit-E-Mail (optional)", { exact: true }).fill("");
  await dialog.getByRole("button", { name: "Speichern", exact: true }).click();

  await expect(dialog).toHaveCount(0);
  expect(await loadProject()).toEqual({ commitName: "", commitEmail: "" });
});
