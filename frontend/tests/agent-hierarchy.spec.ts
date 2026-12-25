import { expect, test } from "@playwright/test";
import { installPushFixture } from "./fixtures/push-fixture";
import {
  bootstrapData,
  isTranscriptQuery,
  selectedAgentId,
} from "./fixtures/bootstrap-data";

import { agent, config, project, transcript } from "./fixtures/visual-data";

for (const mobile of [false, true]) {
  test(`drawer keeps subagents under their conversation: ${mobile ? "mobile" : "desktop"}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: mobile ? 390 : 1440, height: 950 });
    const main = {
      ...agent,
      id: "main",
      name: "Main conversation",
      role: "main",
      parentId: "",
      status: mobile ? "running" : "idle",
    };
    const child = {
      ...main,
      id: "child",
      name: "Research worker",
      role: "subagent",
      parentId: main.id,
      status: "idle",
    };
    const other = {
      ...main,
      id: "other",
      name: "Other conversation",
      status: "idle",
    };
    let removals = 0;
    let records = [
      child,
      other,
      { ...child, id: "reviewer", name: "Auto-Approver", role: "approver" },
      main,
    ];
    const resolve = async (
      query: string,
      variables: Record<string, any> = {},
    ) => {
      const send = (data: unknown) =>
        bootstrapData(query, data, { agents: records });
      if (query.includes("status{"))
        return send({ status: { authenticated: true, needsSetup: false } });
      if (query.includes("agentRemovalBusy")) {
        expect(variables.agentId).toBe(main.id);
        return send({ agentRemovalBusy: mobile });
      }
      if (query.includes("deleteResource")) {
        removals++;
        expect(variables.stopRunning).toBe(mobile);
        records = records.filter(
          (record) => record.id !== main.id && record.parentId !== main.id,
        );
        return send({ deleteResource: true });
      }
      if (isTranscriptQuery(query))
        return send({
          ...transcript,
          agent:
            records.find(
              (record) => record.id === selectedAgentId(variables),
            ) ?? child,
          messages: [],
          jobs: [],
          questions: [],
        });
      if (query.includes("agents:conversations(workspaceId:"))
        return send({ project, agents: records });
      return send(config);
    };
    const push = await installPushFixture(page, resolve);
    await page.route("**/graphql", async (route) => {
      const { query, variables = {} } = route.request().postDataJSON();
      const data = await resolve(query, variables);
      if (query.trimStart().startsWith("mutation")) await push.push();
      await route.fulfill({ json: { data } });
    });
    await page.goto(`/#/projects/${project.id}?agent=${child.id}`);
    const menu = page.getByRole("button", { name: "Menü öffnen", exact: true });
    if (mobile) await menu.click();
    const navigation = page.getByRole("navigation", {
      name: "Projekte und Unterhaltungen",
    });
    const children = navigation.getByRole("list", {
      name: "Subagenten von Main conversation",
      exact: true,
    });
    await expect(
      children.getByRole("link", { name: child.name, exact: true }),
    ).toHaveAttribute("aria-current", "page");
    await expect(children.getByRole("link")).toHaveCount(1);
    await expect(
      navigation
        .getByRole("list", { name: "Unterhaltungen", exact: true })
        .locator(":scope > li"),
    ).toHaveCount(2);
    await expect(
      navigation.getByText("Auto-Approver", { exact: true }),
    ).toHaveCount(0);
    await expect(
      navigation.getByRole("link", { name: other.name, exact: true }),
    ).toBeVisible();
    await expect(
      page.locator('[data-slot="drawer-content"][data-entering="true"]'),
    ).toHaveCount(0);
    await page.screenshot({
      path: test.info().outputPath("agent-hierarchy.png"),
    });
    await navigation
      .getByRole("button", {
        name: "Aktionen für Main conversation",
        exact: true,
      })
      .click();
    await page
      .getByRole("menuitem", { name: "Entfernen", exact: true })
      .click();
    const dialog = page.getByRole("dialog", {
      name: "Entfernen bestätigen",
      exact: true,
    });
    if (mobile) {
      await expect(dialog.getByText(/laufen noch Aufgaben/)).toBeVisible();
      await dialog.getByRole("button", { name: "Abbrechen" }).click();
      expect(removals).toBe(0);
      await navigation
        .getByRole("button", {
          name: "Aktionen für Main conversation",
          exact: true,
        })
        .click();
      await page
        .getByRole("menuitem", { name: "Entfernen", exact: true })
        .click();
    }
    await dialog
      .getByRole("button", {
        name: mobile ? "Stoppen und entfernen" : "Entfernen",
        exact: true,
      })
      .click();
    await expect(page).toHaveURL(new RegExp(`#/projects/${project.id}$`));
    if (mobile) await menu.click();
    await expect(
      navigation.getByRole("link", { name: child.name, exact: true }),
    ).toHaveCount(0);
    await expect(
      navigation.getByRole("link", { name: other.name, exact: true }),
    ).toBeVisible();
  });
}
