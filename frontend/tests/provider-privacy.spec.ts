import { expect, test } from "@playwright/test";
import { installPushFixture } from "./fixtures/push-fixture";
import { adminStatus, config, gitConnections } from "./fixtures/visual-data";

const providers = [
  ["computecheap", "Compute Cheap", /HTTPS/],
  ["nearai", "NEAR AI", /Abliterated/],
  ["privatemode", "Privatemode", /[Pp]ost-[Qq]uantum/],
  ["lebrel", "Lebrel", /Uncensored/],
  ["redpill", "RedPill", /Phala/],
] as const;

test("fixed inference endpoints and subscription keys", async ({ page }) => {
  const reads = (query: string) => {
    if (/\bstatus\s*\{/.test(query)) return { status: adminStatus };
    if (query.includes("gitConnections")) return { gitConnections };
    if (query.includes("sidebarAgents")) return { sidebarAgents: [] };
    return {
      ...config,
      providers: [],
      providerKinds: [
        ...config.providerKinds,
        ...providers.map(([id, name]) => ({ id, name, authMethods: ["api"] })),
      ],
    };
  };
  await installPushFixture(page, reads);
  let saved: Record<string, unknown> | undefined;
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    if (query.includes("saveProvider(")) {
      saved = variables.input;
      return route.fulfill({
        json: {
          data: { saveProvider: { ...saved, id: "new", connected: true } },
        },
      });
    }
    return route.fulfill({ json: { data: reads(query) } });
  });
  await page.goto("/#/providers");
  await page
    .getByRole("button", { name: /Provider hinzufügen|Add provider/i })
    .click();
  const dialog = page.locator('[data-slot="modal-dialog"]:not([data-exiting])');
  const select = dialog.getByRole("combobox", {
    name: "Provider",
    exact: true,
  });
  const key = dialog.locator('[name="input.credential"]');
  for (const [, name, note] of providers) {
    await key.fill("discard-on-provider-switch");
    await select.selectOption({ label: name });
    await expect(key).toHaveValue("");
    await expect(dialog.getByText(note)).toBeVisible();
    await expect(dialog.locator('[name="input.baseUrl"]')).toHaveCount(0);
  }
  await dialog.getByLabel("Name", { exact: true }).fill("Personal plan");
  const save = dialog.getByRole("button", { name: /^(Speichern|Save)$/ });
  await save.click();
  await expect(key).toBeFocused();
  await key.fill("test-only");
  await dialog
    .locator('select[name="input.billingMode"]')
    .selectOption({ index: 1 });
  await save.click();
  await expect
    .poll(() => saved)
    .toMatchObject({
      kind: "redpill",
      billingMode: "fixed",
      baseUrl: "",
      authMode: "api",
      credential: "test-only",
    });
});
