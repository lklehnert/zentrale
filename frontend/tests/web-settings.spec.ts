import { expect, test } from "@playwright/test";

test("admin switches web providers without reusing or revealing API keys", async ({
  page,
}, testInfo) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  async function request(query: string) {
    const response = await page.request.post("/graphql", { data: { query } });
    const result = await response.json();
    expect(result.errors).toBeUndefined();
    return result.data;
  }
  if ((await request("{status{needsSetup}}")).status.needsSetup) {
    await request(
      'mutation{setup(password:"browser test password",commitIdentity:{name:"Setup",email:"setup@example.test"})}',
    );
  } else {
    await request('mutation{login(password:"browser test password")}');
  }
  const read = "{webSettings{provider parallelKeySet tinfoilKeySet}}";
  const initial = (await request(read)).webSettings;
  expect(initial).toEqual({
    provider: "auto",
    parallelKeySet: false,
    tinfoilKeySet: false,
  });
  await page.goto("/#/admin-settings/chat");
  const area = page.getByRole("region", { name: "Websuche und Seitenabruf" });
  const open = area.getByRole("button", { name: "Websuche konfigurieren" });
  const modal = page.getByRole("dialog", { name: "Websuche konfigurieren" });
  const key = modal.locator('input[type="password"]');
  const save = modal.getByRole("button", { name: "Speichern", exact: true });
  async function select(label: string) {
    await modal.getByLabel("Suchanbieter").selectOption({ label });
  }
  try {
    await open.click();
    await select("Parallel · EU");
    await expect(modal).toContainText("ZDR");
    await key.fill("discard-on-provider-change");
    await select("Tinfoil · TEE");
    await expect(key).toHaveValue("");
    await expect(modal).toContainText("Context.dev");
    await save.click();
    await expect(key).toBeFocused();
    await page.screenshot({
      animations: "disabled",
      path: testInfo.outputPath("desktop.png"),
    });
    await key.fill("fixture-tinfoil");
    await save.click();
    await expect(modal).toBeHidden();
    await expect(area).toContainText("Tinfoil · TEE");
    await page.setViewportSize({ width: 390, height: 844 });
    await open.click();
    await expect(key).toHaveValue("");
    await select("Parallel · EU");
    await page.screenshot({
      animations: "disabled",
      path: testInfo.outputPath("mobile.png"),
    });
    await key.fill("fixture-parallel");
    await save.click();
    await expect(modal).toBeHidden();
    await expect(area).toContainText("Parallel · EU");
    expect((await request(read)).webSettings).toEqual({
      provider: "parallel",
      parallelKeySet: true,
      tinfoilKeySet: true,
    });
    await open.click();
    await select("Tinfoil · TEE");
    await expect(key).toHaveValue("");
    await save.click();
    await expect(modal).toBeHidden();
    await expect(area).toContainText("Tinfoil · TEE");
    await open.click();
    await select("Automatisch");
    await modal.getByText("Gespeicherten Parallel-Schlüssel löschen").click();
    await modal.getByText("Gespeicherten Tinfoil-Schlüssel löschen").click();
    await save.click();
    await expect(modal).toBeHidden();
    await expect(area).toContainText("Automatisch");
    expect((await request(read)).webSettings).toEqual(initial);
  } finally {
    await request(
      'mutation{saveWebSettings(provider:"auto",parallelKey:"",tinfoilKey:""){provider}}',
    );
  }
});
