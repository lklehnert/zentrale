import { expect, test } from "@playwright/test";
import { adminStatus, config } from "./fixtures/visual-data";

test("regular users cannot open the usage dashboard or find it in settings", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await page.routeWebSocket("**/events?*", () => {});
  let reportRequests = 0;
  await page.route("**/graphql", (route) => {
    const { query } = route.request().postDataJSON();
    if (query.includes("usageReport(")) reportRequests++;
    const data = query.includes("status{")
      ? {
          status: {
            ...adminStatus,
            user: { id: "member", username: "member", role: "user" },
          },
        }
      : config;
    return route.fulfill({ json: { data } });
  });

  await page.goto("/#/usage");
  await expect(page.getByRole("alert")).toContainText(
    "Nur für Administratoren verfügbar.",
  );
  await expect(
    page.getByRole("region", { name: "Verbrauch pro Tag" }),
  ).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "Admin", exact: true }),
  ).toHaveCount(0);
  await page.getByRole("button", { name: "Einstellungen öffnen" }).click();
  const settings = page.getByRole("menu", { name: "Einstellungen" });
  await expect(settings).toBeVisible();
  await expect(
    settings.getByRole("menuitem", { name: "Verbrauch" }),
  ).toHaveCount(0);
  expect(reportRequests).toBe(0);
});

test("usage chart includes empty UTC days and stacks both metrics by the selected dimension", async ({
  page,
}, testInfo) => {
  await page.clock.setFixedTime(new Date("2024-03-05T15:00:00Z"));
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await page.routeWebSocket("**/events?*", () => {});
  const entries = [
    {
      userId: "u1",
      projectId: "p1",
      providerId: "pr1",
      modelId: "m1",
      uncachedTokens: 10,
      cacheWriteTokens: 7,
      cacheWriteLongTokens: 4,
      realCost: 0.25,
    },
    {
      userId: "u2",
      projectId: "",
      providerId: "pr2",
      modelId: "m2",
      uncachedTokens: 30,
      realCost: 0.000094,
    },
    {
      day: "2024-03-01",
      userId: "u1",
      projectId: "p1",
      providerId: "pr1",
      modelId: "m1",
      uncachedTokens: 195,
      realCost: 4,
    },
  ].map((row) => ({
    day: "2024-02-29",
    ...row,
    purpose: "main",
    cachedTokens: 2,
    outputTokens: 3,
    requestCount: 1,
  }));

  await page.route("**/graphql", (route) => {
    const { query, variables } = route.request().postDataJSON();
    if (query.includes("status{"))
      return route.fulfill({ json: { data: { status: adminStatus } } });
    const data = query.includes("usageReport(")
      ? {
          usageReport: entries.filter(
            ({ day }) => variables.from <= day && day < variables.to,
          ),
          users: [
            { id: "u1", name: "Ada" },
            { id: "u2", name: "Lin" },
          ],
          projects: [{ id: "p1", name: "Atlas" }],
          modelProviders: [
            { id: "pr1", name: "Alpha" },
            { id: "pr2", name: "Beta" },
          ],
        }
      : config;
    return route.fulfill({ json: { data } });
  });

  await page.goto("/#/usage");
  const chart = page.getByRole("region", { name: "Verbrauch pro Tag" });
  const bars = chart.locator("[data-usage-day]");
  await expect(bars).toHaveCount(30);
  await expect(bars.first()).toHaveAccessibleName("2024-02-05: 0");
  await expect(bars.last()).toHaveAccessibleName("2024-03-05: 0");

  // Long writes are already included in the reported write count.
  const row = page.getByRole("row").filter({ hasText: "Ada" });
  await expect(row.getByRole("cell").nth(4)).toHaveText("7");
  const activeDay = chart.locator('[data-usage-day="2024-02-29"]');
  const group = chart.getByRole("combobox", { name: "Aufschlüsselung" });
  const legend = chart.getByRole("list", { name: "Legende" });

  for (const [value, labels] of [
    ["userId", ["Ada", "Lin"]],
    ["projectId", ["Atlas", "Ohne Projekt"]],
    ["modelId", ["m1", "m2"]],
    ["providerId", ["Alpha", "Beta"]],
  ] as const) {
    await group.selectOption(value);
    await expect(activeDay.locator("[data-usage-segment]")).toHaveCount(2);
    await expect(legend.getByRole("listitem")).toHaveText([...labels]);
    await expect(activeDay).toHaveAccessibleName(
      `2024-02-29: 50 · ${labels[0]}: 15 · ${labels[1]}: 35`,
    );
  }

  const tooltip = page.getByRole("tooltip");
  // This point is above the stack, which is only a quarter of the plot height.
  const aboveStack = { position: { x: 2, y: 4 } };
  await activeDay.hover(aboveStack);
  await expect(tooltip).toContainText("29. Februar 2024");
  await expect(tooltip.locator("dt")).toHaveText(["Alpha", "Beta"]);
  await expect(tooltip.locator("dd")).toHaveText(["15", "35"]);
  await expect(tooltip).toContainText(/Summe\s*50/);
  await chart.locator('[data-usage-day="2024-03-01"]').hover();
  await expect(tooltip).toContainText("1. März 2024");
  await expect(tooltip.locator("dt")).toHaveText(["Alpha"]);

  const cost = chart.getByRole("button", { name: "Kosten", exact: true });
  await cost.click();
  await expect(activeDay).toHaveAccessibleName(
    /2024-02-29: 0,250094.*Alpha: 0,25.*Beta: 0,000094/,
  );
  await activeDay.hover(aboveStack);
  await expect(tooltip.locator("dd")).toHaveText([
    /0,25\s*\$/,
    /0,000094\s*\$/,
  ]);
  await expect(tooltip).toContainText(/Summe\s*0,250094\s*\$/);
  await cost.hover();
  await expect(tooltip).toHaveCount(0);

  await chart.locator('[data-usage-day="2024-03-01"]').focus();
  await page.keyboard.press("Shift+Tab");
  await expect(activeDay).toBeFocused();
  await expect(tooltip).toContainText(/Summe\s*0,250094\s*\$/);
  await page.screenshot({
    path: testInfo.outputPath("usage-stacked.png"),
    animations: "disabled",
  });
  await page.keyboard.press("Escape");
  await expect(tooltip).toHaveCount(0);

  await page.getByLabel("Bis (exklusiv)").fill("2024-02-08");
  await expect(bars).toHaveCount(3);
  await expect(chart.locator("[data-usage-segment]")).toHaveCount(0);
  await expect(legend).toHaveCount(0);
  await expect(
    page.getByText("Für diesen Zeitraum gibt es keine Nutzung."),
  ).toBeVisible();
  // Returning from an invalid range to the identical prior query must
  // restore the last valid data even if the server response is unchanged.
  await page.getByLabel("Bis (exklusiv)").fill("2024-02-05");
  await expect(page.getByRole("alert")).toContainText("gültigen Zeitraum");
  await page.getByLabel("Bis (exklusiv)").fill("2024-02-08");
  await expect(bars).toHaveCount(3);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByLabel("Bis (exklusiv)").fill("2024-03-06");
  await expect(row.getByRole("cell").nth(4)).toHaveText("7");
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth - innerWidth,
    ),
  ).toBeLessThanOrEqual(1);
});
