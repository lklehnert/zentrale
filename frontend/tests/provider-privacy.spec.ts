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
  for (const [, name, note] of providers) {
    await dialog.locator('[data-field="kind"] button:visible').first().click();
    await page.getByRole("option", { name, exact: true }).click();
    await expect(dialog.getByText(note)).toBeVisible();
    await expect(dialog.locator('[data-field="baseUrl"]')).toHaveCount(0);
  }
  await dialog.locator('[data-field="name"] input').fill("Personal plan");
  const save = dialog.getByRole("button", { name: /^(Speichern|Save)$/ });
  await save.click();
  const key = dialog.locator('[data-field="credential"] input');
  await expect(key).toBeFocused();
  await key.fill("test-only");
  await dialog
    .getByRole("button", {
      name: /Nach Verbrauch|Pay as you go/i,
    })
    .first()
    .click();
  await page.getByRole("option", { name: /Festpreis|Fixed price/i }).click();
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
