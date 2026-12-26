// Called from the SSH fixture once Goose has prepared a real Git proposal.
import { chromium, expect } from "@playwright/test";

const [baseURL, chat, branch] = process.argv.slice(2);
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM_PATH,
  args: [
    "--enable-unsafe-swiftshader",
    "--use-angle=swiftshader",
    "--disable-webgpu",
  ],
});
try {
  const ctx = await browser.newContext({
    baseURL,
    viewport: { width: 1207, height: 712 },
  });
  const result = await ctx.request.post("/api", {
    headers: { Origin: baseURL },
    data: {
      query: "login",
      variables: { username: "admin", password: "ci-only-test-password" },
    },
  });
  expect(result.ok()).toBe(true);
  const page = await ctx.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("/#/chats/" + chat);
  const draft = page.locator("#draft");
  const command = async (value) => {
    await expect(page.locator("#panel")).toBeHidden();
    await draft.fill(value);
    await draft.press("Enter");
  };
  await command("/machine");
  const target = page.locator('[name="target"]');
  const remote = page.locator('[name="remoteGoose"]');
  await expect(target.locator("option:checked")).toHaveText("Pool · Pool");
  await expect(remote).toBeChecked();
  await target.selectOption({ index: 0 });
  await expect(remote).toBeHidden();
  await target.selectOption({ label: "Pool · Pool" });
  await remote.uncheck();
  await expect(page.locator("#controls")).toContainText("Nur Git-Abfragen");
  await page.locator("#apply").click();
  await command("/machine");
  await expect(remote).not.toBeChecked();
  await remote.check();
  await expect(page.locator("#controls")).toContainText("aktuelle Nachricht");
  await page.locator("#apply").click();
  await expect(remote).toBeHidden();
  await command("/repo");
  const operation = page.locator('[name="query.operation"]');
  const search = page.locator('[name="query.query"]');
  await expect(operation).toBeVisible();
  await expect(search).toBeHidden();
  await operation.selectOption({ label: "Nach Text suchen" });
  await expect(search).toBeVisible();
  await operation.selectOption({ label: "Datei lesen" });
  await expect(search).toBeHidden();
  await page.locator('[name="query.path"]').fill("README.md");
  await page.locator("#apply").click();
  await expect(page.locator("pre.preview")).toHaveText(
    "only committed contents\n",
    { timeout: 15000 },
  );
  await page.keyboard.press("Escape");

  await command("/activity");
  await expect(page.locator(".preview.activity")).toContainText("Git-Quelle");
  await page.keyboard.press("Escape");

  await command("/diff");
  const review = page.locator(".git-review");
  await expect(review).toContainText(branch);
  await expect(review.locator(".added")).toContainText("proposed change");
  await expect(review.locator(".removed")).toContainText(
    "only committed contents",
  );
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.locator("#dismiss")).toBeVisible();
  expect(
    await page
      .locator("#panel")
      .evaluate((p) => p.scrollWidth <= p.clientWidth),
  ).toBe(true);
  await review.locator("summary").click();
  await expect(review.locator("pre.patch")).toContainText("+proposed change");
  await page.locator('[name="message"]').fill("Reviewed");
  await page.locator("#apply").click();
  await expect(page.locator("#heading")).toHaveText("Push abgeschlossen.", {
    timeout: 15000,
  });
  expect(errors).toEqual([]);
} finally {
  await browser.close();
}
