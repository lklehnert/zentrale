import { expect, test } from "@playwright/test";
import { installPushFixture } from "./fixtures/push-fixture";
import { adminStatus, config } from "./fixtures/visual-data";

test("imports a hidden VPN profile, tests, enables, replaces, disables and deletes it", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  const empty = {
    state: "off",
    available: true,
    configured: false,
    enabled: false,
    endpoint: "",
    addresses: "",
    dns: "",
    lastHandshake: "",
  };
  let settings = { ...empty };
  const calls: string[] = [];
  const secret = "PrivateKey = synthetic-secret";
  const resolve = (q: string) =>
    q.includes("vpnSettings")
      ? { vpnSettings: settings }
      : { ...config, status: adminStatus };
  const push = await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    const { query, variables } = route.request().postDataJSON();
    if (!query.includes("configureVpn"))
      return route.fulfill({ json: { data: resolve(query) } });
    const { action, profile } = variables;
    calls.push(action);
    if (profile === "broken")
      return route.fulfill({
        json: { errors: [{ message: "WireGuard handshake timed out" }] },
      });
    const endpoint =
      profile === "replacement" ? "192.0.2.2:443" : "192.0.2.1:51820";
    if (action === "probe")
      return route.fulfill({
        json: {
          data: { configureVpn: { ...empty, state: "verified", endpoint } },
        },
      });
    if (action === "save") expect(profile).toContain(secret);
    if (!["save", "enable"].includes(action)) expect(profile).toBeUndefined();
    settings =
      action === "delete"
        ? { ...empty }
        : {
            ...settings,
            endpoint,
            configured: true,
            enabled: action === "enable",
            state: action === "enable" ? "active" : "off",
            dns: "10.0.0.1",
            addresses: "10.0.0.2/32",
          };
    await push.push();
    return route.fulfill({ json: { data: { configureVpn: settings } } });
  });
  await page.goto("/#/admin-settings/vpn");
  const dialog = page.getByRole("dialog");
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  const upload = (value: string) =>
    dialog.getByLabel("WireGuard-Datei").setInputFiles({
      name: "wg.conf",
      mimeType: "text/plain",
      buffer: Buffer.from(value),
    });
  await button("Ausgehendes VPN").click();
  await button("Profil importieren").click();
  await upload("x".repeat(16385));
  await expect(dialog.getByText(/16 KiB/)).toBeVisible();
  await upload(`[Interface]\n${secret}`);
  await expect(dialog.getByLabel("Profiltext einfügen")).toHaveValue("");
  await expect(dialog).not.toContainText(secret);
  await button("Verbindung testen").click();
  await expect(dialog.getByText(/Handshake erfolgreich/)).toBeVisible();
  await button("Nur speichern").click();
  await expect(page.getByText("192.0.2.1:51820")).toBeVisible();
  await button("VPN aktivieren").click();
  await dialog
    .getByRole("button", { name: "VPN aktivieren", exact: true })
    .click();
  await expect(page.getByText("Tunnel aktiv")).toBeVisible();
  await button("Profil wechseln").click();
  await dialog.getByLabel("Profiltext einfügen").evaluate((element) => {
    const data = new DataTransfer();
    data.setData("text/plain", "broken");
    element.dispatchEvent(
      new ClipboardEvent("paste", { clipboardData: data, cancelable: true }),
    );
  });
  await expect(dialog.getByLabel("Profiltext einfügen")).toHaveValue("");
  await expect(dialog).not.toContainText("broken");
  await button("VPN wechseln").click();
  await expect(dialog.getByText(/nicht rechtzeitig/)).toBeVisible();
  await upload("replacement");
  await button("VPN wechseln").click();
  await expect(page.getByText("192.0.2.2:443")).toBeVisible();
  for (const name of ["VPN deaktivieren", "Profil löschen"]) {
    await button(name).click();
    await dialog.getByRole("button", { name, exact: true }).click();
    await expect(
      dialog.getByRole("heading", { name: "WireGuard", exact: true }),
    ).toBeVisible();
  }
  await expect(button("Profil importieren")).toBeVisible();
  expect(calls).toEqual([
    "probe",
    "save",
    "enable",
    "enable",
    "enable",
    "disable",
    "delete",
  ]);
  expect(
    await page.evaluate(() => JSON.stringify([localStorage, sessionStorage])),
  ).not.toContain(secret);
});
