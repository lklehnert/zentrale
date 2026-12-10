import { expect, test } from "@playwright/test";

import { installPushFixture } from "./fixtures/push-fixture";
import { adminStatus, config, gitConnections } from "./fixtures/visual-data";

for (const width of [1440, 390]) {
  test(`settings show the saved identity and keep edits inside its dialog: ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.addInitScript(() =>
      localStorage.setItem("zentrale-locale", "de"),
    );
    const resolve = (query: string) => {
      if (query.includes("status{")) return { status: adminStatus };
      if (query.includes("gitConnections")) return { gitConnections };
      if (query.includes("huggingFaceConnection"))
        return {
          huggingFaceConnection: {
            connected: false,
            userName: "",
            authMode: "",
            checkedAt: "",
            oauthConfigured: false,
            oauthClientId: "",
            oauthConfidential: false,
            login: { id: "", authorizationUrl: "", expiresAt: "" },
          },
        };
      return config;
    };
    await installPushFixture(page, resolve);
    await page.route("**/graphql", async (route) => {
      const { query } = route.request().postDataJSON();
      return route.fulfill({ json: { data: resolve(query) } });
    });
    await page.goto("/#/settings");
    const identity = page.getByRole("region", {
      name: "Standard-Identität für Commits",
      exact: true,
    });
    await expect(
      identity.getByText(config.commitIdentity.name, { exact: true }),
    ).toBeVisible();
    await expect(page.locator('input[type="password"]')).toHaveCount(0);
    await page.screenshot({
      path: `artifacts/ui/settings-overview-${width}.png`,
      fullPage: true,
      animations: "disabled",
    });

    await identity
      .getByRole("button", { name: "Bearbeiten", exact: true })
      .click();
    const dialog = page.getByRole("dialog", {
      name: "Standard-Identität für Commits",
      exact: true,
    });
    await dialog
      .getByLabel("Name für Commits", { exact: true })
      .fill("Discard this draft");
    await dialog
      .getByRole("button", { name: "Schließen", exact: true })
      .click();
    await identity
      .getByRole("button", { name: "Bearbeiten", exact: true })
      .click();
    await expect(
      dialog.getByLabel("Name für Commits", { exact: true }),
    ).toHaveValue(config.commitIdentity.name);
    await dialog
      .getByRole("button", { name: "Schließen", exact: true })
      .click();

    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth - innerWidth,
      ),
    ).toBeLessThanOrEqual(1);
  });
}
