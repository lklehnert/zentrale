import { expect, test } from "@playwright/test";

test("short chat memories can be enabled, edited, disabled and removed", async ({
  page,
}) => {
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

  await page.goto("/#/settings/chat");
  await page.getByRole("button", { name: "Erinnerungen", exact: true }).click();
  const memory = page.getByRole("dialog", {
    name: "Erinnerungen",
    exact: true,
  });
  const enabled = memory.getByRole("switch", {
    name: "Erinnerungen verwenden",
  });
  await expect(enabled).toBeChecked();
  await enabled.click();
  await expect(enabled).not.toBeChecked();
  await enabled.click();
  await expect(enabled).toBeChecked();

  const initial = "Zusammenfassungen beginnen mit einer kurzen Liste.";
  const updated = "Zusammenfassungen beginnen mit drei Stichpunkten.";
  await memory.getByRole("button", { name: "Erinnerung hinzufügen" }).click();
  const add = page.getByRole("dialog", { name: "Erinnerung hinzufügen" });
  await add.getByRole("textbox", { name: "Erinnerung" }).fill(initial);
  await add.getByRole("button", { name: "Speichern" }).click();
  await expect(memory.getByText(initial)).toBeVisible();

  await memory.getByRole("button", { name: "Bearbeiten" }).click();
  const edit = page.getByRole("dialog", { name: "Erinnerung bearbeiten" });
  await edit.getByRole("textbox", { name: "Erinnerung" }).fill(updated);
  await edit.getByRole("button", { name: "Speichern" }).click();
  await expect(memory.getByText(updated)).toBeVisible();

  await enabled.click();
  await expect(enabled).not.toBeChecked();
  await expect(memory.getByText(updated)).toBeVisible();
  await memory.getByRole("button", { name: "Löschen" }).click();
  await page
    .getByRole("dialog", { name: "Erinnerung löschen" })
    .getByRole("button", { name: "Löschen" })
    .click();
  await expect(memory.getByText("Noch keine Erinnerungen.")).toBeVisible();
});
