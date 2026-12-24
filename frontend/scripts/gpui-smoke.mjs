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
  await graphql(
    'mutation($password:String!){setup(password:$password,commitIdentity:{name:"Browser Test",email:"browser@example.test"})}',
    { password: randomUUID() },
  );
  const { createShortChat: first } = await graphql(
    "mutation{createShortChat{id}}",
  );
  const url = "/app/#/chats/" + first.id;
  const wasm = page.waitForResponse((r) => r.url().endsWith(".wasm"));
  await page.goto(url);
  const headers = (await wasm).headers();
  expect(headers["content-type"]).toBe("application/wasm");
  expect(headers["content-encoding"]).toBe("gzip");
  const draft = page.getByRole("textbox", { name: "Nachricht" });
  await expect(draft).toBeVisible({ timeout: 30000 });
  await expect(page.locator("canvas")).toBeVisible();
  const text = "Entwurf im ersten Gespräch";
  await draft.fill(text);

  // The new-chat action is drawn on GPUI's canvas.
  await page.mouse.click(128, 92);
  await page.waitForURL(
    (u) => u.hash.startsWith("#/chats/") && !u.hash.endsWith(first.id),
  );
  await expect(draft).toHaveValue("");
  await expect(draft).toBeVisible();
  await page.goBack();
  await expect(page).toHaveURL(url);
  await expect(draft).toHaveValue(text);
  await page.setViewportSize({ width: 390, height: 809 });
  await draft.press("Shift+Enter");
  await expect(draft).toHaveValue(text + "\n");
  const submitted = page.waitForResponse(
    (r) =>
      r.url().endsWith("/graphql") &&
      r.request().postData()?.includes("submitInput"),
  );
  await draft.press("Enter");
  const receipt = await (await submitted).json();
  expect(receipt.data?.submitInput.id).toBeTruthy();
  await expect(draft).toHaveValue("");
  expect(errors).toEqual([]);
} finally {
  await browser.close();
}
