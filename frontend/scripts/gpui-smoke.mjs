// Runs only against a fresh, in-memory test instance. No external model needed.
import { chromium, expect } from "@playwright/test";
import { randomUUID } from "node:crypto";

const port = Number(process.argv[2]);
if (!Number.isInteger(port) || port < 1 || port > 65535)
  throw new Error("Usage: node scripts/gpui-smoke.mjs <local test port>");

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM_PATH,
  args: [
    "--enable-unsafe-swiftshader",
    "--use-angle=swiftshader",
    "--disable-webgpu",
  ],
});
try {
  const page = await browser.newPage({
    baseURL: "http://127.0.0.1:" + port,
    viewport: { width: 1140, height: 736 },
  });
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  async function graphql(query, variables) {
    const response = await page.request.post("/graphql", {
      data: { query, variables },
    });
    const { data, errors } = await response.json();
    if (errors?.length) throw new Error(errors[0].message);
    return data;
  }

  expect((await graphql("{status{needsSetup}}")).status.needsSetup).toBe(true);
  const wasm = page.waitForResponse((r) => r.url().endsWith(".wasm"));
  await page.goto("/app/");
  const headers = (await wasm).headers();
  expect(headers["content-type"]).toBe("application/wasm");
  expect(headers["content-encoding"]).toBe("gzip");
  const password = randomUUID();
  await page.locator('[name="password"]').fill(password);
  await page.locator('[name="confirm"]').fill("different");
  await page.locator('[name="identity.name"]').fill("Browser Test");
  await page.locator('[name="identity.email"]').fill("browser@example.test");
  await page.getByRole("button", { name: "Konto erstellen" }).click();
  await expect(page.getByRole("alert")).toContainText("stimmen nicht überein");
  await page.locator('[name="confirm"]').fill(password);
  await page.getByRole("button", { name: "Konto erstellen" }).click();
  await expect(page.locator("canvas")).toBeVisible({ timeout: 30000 });
  expect(
    (await graphql("{commitIdentity{name email}}")).commitIdentity,
  ).toEqual({ name: "Browser Test", email: "browser@example.test" });
  const { createShortChat: first } = await graphql(
    "mutation{createShortChat{id}}",
  );
  const url = "/app/#/chats/" + first.id;
  await page.goto(url);
  const draft = page.getByRole("textbox", { name: "Nachricht" });
  await expect(draft).toBeVisible({ timeout: 30000 });
  await expect(page.locator("canvas")).toBeVisible();
  const text = "Entwurf im ersten Gespräch";
  await draft.fill(text);
  const uploads = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && request.url().includes("/attachments/"))
      uploads.push(new URL(request.url()));
  });
  const file = {
    name: "Daten & März #1.zip",
    mimeType: "application/zip",
    buffer: Buffer.from("504b0506" + "00".repeat(18), "hex"),
  };
  // The text area is visible just before the first canvas frame is drawn.
  await expect(async () => {
    const chooser = page.waitForEvent("filechooser", { timeout: 1500 });
    await page.mouse.click(336, 684, { delay: 75 });
    await (await chooser).setFiles(file);
  }).toPass({ timeout: 10000 });

  // The new-chat action is drawn on GPUI's canvas.
  await page.mouse.click(128, 92, { delay: 75 });
  await page.waitForURL(
    (u) => u.hash.startsWith("#/chats/") && !u.hash.endsWith(first.id),
  );
  await expect(draft).toHaveValue("");
  await expect(draft).toBeVisible();
  await page.goBack();
  await expect(page).toHaveURL(url);
  await expect(draft).toHaveValue(text);
  expect(uploads).toHaveLength(0);
  await page.setViewportSize({ width: 390, height: 809 });
  await draft.press("Shift+Enter");
  await expect(draft).toHaveValue(text + "\n");
  const submitted = page.waitForResponse(
    (r) =>
      r.url().endsWith("/graphql") &&
      r.request().postData()?.includes("submitInput"),
  );
  await draft.press("Enter");
  const response = await submitted;
  const receipt = await response.json();
  expect(receipt.data?.submitInput.id).toBeTruthy();
  await expect(draft).toHaveValue("");
  const { attachmentIds } = response.request().postDataJSON().variables;
  expect(attachmentIds).toHaveLength(1);
  const path = "/attachments/" + first.id + "/" + attachmentIds[0];
  expect(uploads).toHaveLength(1);
  expect(uploads[0].pathname).toBe(path);
  expect(uploads[0].searchParams.get("name")).toBe(file.name);
  // The receipt confirms submission. The worker appends to history asynchronously.
  await expect
    .poll(
      async () => {
        const { recentMessages } = await graphql(
          "query($id:String!){recentMessages(agentId:$id){attachments{id name size}}}",
          { id: first.id },
        );
        return recentMessages.flatMap((m) => m.attachments);
      },
      { timeout: 10000 },
    )
    .toEqual([
      { id: attachmentIds[0], name: file.name, size: file.buffer.length },
    ]);
  const download = await page.request.get(path + "?download=1");
  expect(download.ok()).toBe(true);
  expect(download.headers()["content-disposition"]).toMatch(/^attachment/);
  expect(await download.body()).toEqual(file.buffer);
  expect(errors).toEqual([]);
} finally {
  await browser.close();
}
