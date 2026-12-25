import { expect, test } from "@playwright/test";
import { bootstrapData } from "./fixtures/bootstrap-data";
import { installPushFixture } from "./fixtures/push-fixture";
import { agents, config, project, transcript } from "./fixtures/visual-data";

test("project maintenance is visible on open chats and deep links", async ({
  page,
}) => {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const another = {
    ...project,
    id: "another-project",
    name: "Anderes Projekt",
  };
  type Operation = {
    id: string;
    kind: string;
    phase: string;
    active: boolean;
    error: string;
    machineId: string;
    poolId: string;
  };
  let operation: Operation | null = null;
  const resolve = (query: string, variables: Record<string, unknown> = {}) => {
    if (query.includes("status{"))
      return {
        status: {
          authenticated: true,
          needsSetup: false,
          oidc: false,
          user: { id: "initial-admin", role: "admin" },
        },
      };
    if (query.includes("conversation(id:")) {
      const selected =
        variables.projectId === another.id
          ? another
          : { ...project, operation };
      return bootstrapData(
        query,
        { ...config, ...transcript },
        { project: selected },
      );
    }
    return {
      ...config,
      agents,
      projects: [{ ...project, operation }, another],
    };
  };
  const push = await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    await route.fulfill({ json: { data: resolve(query, variables) } });
  });
  const href = `/#/projects/${project.id}`;
  await page.goto(href);
  const composer = page.getByRole("textbox", {
    name: "Aufgabe oder neue Instruktion",
  });
  await expect(composer).toBeVisible();
  operation = {
    id: "operation",
    kind: "move",
    phase: "stopping",
    active: true,
    error: "",
    machineId: "target",
    poolId: "",
  };
  await push.push();
  await expect(
    page.getByRole("progressbar", { name: "Projekt wird umgezogen" }),
  ).toBeVisible();
  await expect(
    page.getByText("Schritt 1 von 3", { exact: true }),
  ).toBeVisible();
  await expect(composer).toHaveCount(0);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator("[inert].grayscale")).toHaveCount(1);

  operation = { ...operation, phase: "cleanup" };
  await page.goto(href + "?view=editor");
  await page.reload();
  await expect(
    page.getByText("Schritt 3 von 3", { exact: true }),
  ).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.goto(`/#/projects/${another.id}`);
  await expect(composer).toBeVisible();
  await expect(page.getByRole("progressbar")).toHaveCount(0);

  await page.goto(href);
  await expect(page.getByRole("progressbar")).toBeVisible();
  operation = null;
  await push.push();
  await expect(page.getByRole("progressbar")).toHaveCount(0);
  await expect(composer).toBeVisible();

  for (const [kind, phase, title] of [
    ["archive", "verifying", "Projekt wird archiviert"],
    ["delete", "cleanup", "Projekt wird gelöscht"],
    ["reset", "resetting", "Projekt-VMs werden zurückgesetzt"],
  ]) {
    operation = {
      id: kind,
      kind,
      phase,
      active: true,
      error: "",
      machineId: "",
      poolId: "",
    };
    await push.push();
    await expect(page.getByRole("progressbar", { name: title })).toBeVisible();
  }
  expect(errors).toEqual([]);
});
