import { expect, test, type Page } from "@playwright/test";
import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";
import {
  adminStatus,
  agent,
  agents,
  config,
  project,
  transcript,
} from "./fixtures/visual-data";
import { largeTextPaste, MAX_ATTACHMENT_BYTES } from "../src/attachments";

const onePixelPNG =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aL1sAAAAASUVORK5CYII=";

test("large text threshold keeps ordinary pastes inline", () => {
  expect(largeTextPaste("a".repeat(12000))).toBe(false);
  expect(largeTextPaste("a".repeat(12001))).toBe(true);
  expect(largeTextPaste("x\n".repeat(200))).toBe(true);
  expect(largeTextPaste("ordinary pasted text")).toBe(false);
});

async function setup(page: Page, account = () => adminStatus.user.id) {
  const submissions: Array<{ attachmentIds: string[]; text: string }> = [];
  await page.addInitScript(() => localStorage.setItem("zentrale-locale", "de"));
  await page.routeWebSocket("**/events?*", () => {});
  await page.route("**/graphql", (route) => {
    const { query, variables = {} } = route.request().postDataJSON();
    let data: unknown = config;
    if (query.includes("status{"))
      data = {
        status: {
          ...adminStatus,
          user: { ...adminStatus.user, id: account() },
        },
      };
    else if (query.includes("prepareAgent"))
      data = { prepareAgent: { connected: true } };
    else if (query.includes("submitInput(")) {
      submissions.push(variables);
      data = {
        submitInput: {
          ...variables,
          status: "pending",
          createdAt: new Date().toISOString(),
          deliveredAt: "0001-01-01T00:00:00Z",
          attachments: [],
        },
      };
    } else if (isTranscriptQuery(query))
      data = {
        ...transcript,
        messages: [],
        recentMessages: [],
        agentInputs: [],
        jobs: [],
        questions: [],
        goal: null,
      };
    else if (query.includes("agents:conversations(workspaceId:"))
      data = { project, agents };
    return route.fulfill({ json: { data: bootstrapData(query, data) } });
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  const input = page.getByRole("textbox", {
    name: "Aufgabe oder neue Instruktion",
  });
  await expect(input).toBeVisible();
  return { input, submissions, form: input.locator("xpath=ancestor::form") };
}

async function paste(page: Page, value: string, image = false) {
  await page
    .getByRole("textbox", { name: "Aufgabe oder neue Instruktion" })
    .evaluate(
      (element, { value, image }) => {
        const data = new DataTransfer();
        if (image)
          data.items.add(
            new File(
              [Uint8Array.from(atob(value), (c) => c.charCodeAt(0))],
              "clipboard.png",
              { type: "image/png" },
            ),
          );
        else data.setData("text/plain", value);
        const event = new ClipboardEvent("paste", {
          bubbles: true,
          cancelable: true,
        });
        Object.defineProperty(event, "clipboardData", { value: data });
        element.dispatchEvent(event);
      },
      { value, image },
    );
}

for (const mobile of [false, true]) {
  test(`image paste and binary drop produce previews and file-only input (${mobile ? "mobile" : "desktop"})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: mobile ? 390 : 1440, height: 950 });
    const { input, submissions, form } = await setup(page);
    const uploads: Array<{ id: string; name: string; bytes: number }> = [];
    await page.route("**/attachments/**", async (route) => {
      const request = route.request();
      const url = new URL(request.url());
      const id = url.pathname.split("/").at(-1)!;
      const name = url.searchParams.get("name")!;
      uploads.push({ id, name, bytes: request.postDataBuffer()?.length ?? 0 });
      return route.fulfill({
        json: {
          id,
          name,
          mimeType: request.headers()["content-type"],
          size: request.postDataBuffer()?.length ?? 0,
          path: "",
          machineId: "",
        },
      });
    });
    await paste(page, onePixelPNG, true);
    const preview = form.getByRole("img", { name: "clipboard.png" });
    await expect(preview).toHaveAttribute("src", /^blob:/);
    await expect
      .poll(() =>
        preview.evaluate((image) => (image as HTMLImageElement).naturalWidth),
      )
      .toBe(1);
    await form.evaluate((element) => {
      const data = new DataTransfer();
      data.items.add(
        new File([new Uint8Array([0, 255, 10, 128])], "binary.dat", {
          type: "application/octet-stream",
        }),
      );
      const event = new DragEvent("drop", { bubbles: true, cancelable: true });
      Object.defineProperty(event, "dataTransfer", { value: data });
      element.dispatchEvent(event);
    });
    await expect(form.getByText("binary.dat", { exact: true })).toBeVisible();
    await expect(input).toHaveValue("");
    await input.press("Enter");
    await expect.poll(() => submissions.length).toBe(1);
    expect(uploads.map((entry) => entry.name)).toEqual([
      "clipboard.png",
      "binary.dat",
    ]);
    expect(uploads[1].bytes).toBe(4);
    expect(submissions[0].attachmentIds).toEqual(
      uploads.map((entry) => entry.id),
    );
    expect(submissions[0].text).toBe("");
    await expect(
      form.getByRole("list", { name: "Anhänge", exact: true }),
    ).toHaveCount(0);
  });
}

test("local code previews are read-only and fit a dark mobile dialog", async ({
  page,
}) => {
  await page.setViewportSize({ width: 360, height: 800 });
  const { form, submissions } = await setup(page);
  const requests: string[] = [];
  page.on("request", (request) => {
    if (/\/(attachments|workspace-file)\//.test(request.url()))
      requests.push(request.url());
  });
  await form.locator('input[type="file"]').setInputFiles([
    {
      name: "farben.ts",
      mimeType: "",
      buffer: Buffer.from(
        'export const farben = ["Rot", "Grün", "Blau"] as const;',
      ),
    },
    {
      name: "tabelle.tex",
      mimeType: "text/plain",
      buffer: Buffer.from("\\section{Farben}"),
    },
  ]);
  await form.getByRole("button", { name: "farben.ts", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "farben.ts" });
  const editor = dialog.locator(".monaco-editor");
  await expect(dialog.locator('[data-mode-id="typescript"]')).toBeVisible();
  await expect(editor).toHaveClass(/vs-dark/);
  await expect(editor.locator("textarea").first()).toHaveJSProperty(
    "readOnly",
    true,
  );
  await expect(editor.locator(".view-lines")).toContainText("Blau");
  expect((await editor.boundingBox())!.width).toBe(360);
  expect(await dialog.evaluate((element) => element.scrollWidth)).toBe(360);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  // TeX has no bundled Monaco tokenizer, but still gets a source viewer.
  await form.getByRole("button", { name: "tabelle.tex", exact: true }).click();
  const tex = page.getByRole("dialog", { name: "tabelle.tex" });
  await expect(
    tex.locator('[data-mode-id="plaintext"] .view-lines'),
  ).toHaveText("\\section{Farben}");
  await page.keyboard.press("Escape");
  await expect(tex).toHaveCount(0);
  expect(submissions).toEqual([]);
  expect(requests).toEqual([]);
});

test("the mobile draft row scrolls independently and previews Markdown without reading project files", async ({
  page,
}) => {
  await page.setViewportSize({ width: 360, height: 800 });
  const { form, input, submissions } = await setup(page);
  const requests: string[] = [];
  page.on("request", (request) => {
    if (/\/(attachments|workspace-file)\//.test(request.url()))
      requests.push(request.url());
  });
  await input.fill("Entwurf");
  await form.locator('input[type="file"]').setInputFiles([
    { name: "Daten.csv", mimeType: "text/csv", buffer: Buffer.alloc(1024) },
    {
      name: "Text.md",
      mimeType: "text/markdown",
      buffer: Buffer.from("# Test\n\n![Bild](privat.png)"),
    },
  ]);
  const list = form.getByRole("list", { name: "Anhänge" });
  await expect(form.getByText("2 Anhänge · 1 KiB")).toBeVisible();
  expect(
    await list.evaluate((element) => element.scrollWidth > element.clientWidth),
  ).toBe(true);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(
    360,
  );
  const button = list.getByRole("button", { name: "Text.md", exact: true });
  await button.scrollIntoViewIfNeeded();
  await button.click();
  const dialog = page.getByRole("dialog", { name: "Text.md" });
  await expect(
    dialog.getByRole("heading", { name: "Test", exact: true }),
  ).toBeVisible();
  await expect(dialog.getByRole("img")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await list.getByRole("button", { name: "Anhang entfernen: Text.md" }).click();
  await expect(list.getByRole("listitem")).toHaveCount(1);
  await expect(input).toHaveValue("Entwurf");
  expect(requests).toEqual([]);
  expect(submissions).toEqual([]);
});

test("text drafts follow the current account even for the same shared conversation", async ({
  page,
}) => {
  let user = "one";
  const { input } = await setup(page, () => user);
  await input.fill("Only for the first account");
  await expect
    .poll(() => page.evaluate(() => JSON.stringify(sessionStorage)))
    .toContain("Only for the first account");
  user = "two";
  await page.reload();
  await input.fill("Only for the second account");
  await expect
    .poll(() => page.evaluate(() => JSON.stringify(sessionStorage)))
    .toContain("Only for the second account");
  user = "one";
  await page.reload();
  await expect(input).toHaveValue("Only for the first account");
  user = "";
  await page.reload();
  await input.fill("Without an account");
  await input.press("ArrowUp");
  expect(
    await page.evaluate(() => JSON.stringify(sessionStorage)),
  ).not.toContain("Without an account");
});

test("draft files survive navigation and reload without uploading until send", async ({
  page,
}) => {
  const { form, input, submissions } = await setup(page);
  const uploads: Record<string, Buffer> = {};
  await page.route("**/attachments/**", (route) => {
    const request = route.request();
    const url = new URL(request.url());
    const name = url.searchParams.get("name")!;
    const bytes = request.postDataBuffer()!;
    uploads[name] = bytes;
    return route.fulfill({
      json: {
        id: url.pathname.split("/").at(-1),
        name,
        mimeType: request.headers()["content-type"],
        size: bytes.length,
        path: "",
        machineId: "",
      },
    });
  });

  await input.fill("Projektentwurf mit Bild");
  await form.locator('input[type="file"]').setInputFiles([
    {
      name: "clipboard.png",
      mimeType: "image/png",
      buffer: Buffer.from(onePixelPNG, "base64"),
    },
    {
      name: "entfernen.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("remove this file"),
    },
  ]);
  await form
    .getByRole("button", { name: "Anhang entfernen: entfernen.txt" })
    .click();
  await expect(form.getByText("Anhänge werden gespeichert …")).toBeHidden();

  const projectURL = page.url();
  await page.goto("/#/chats");
  const shortInput = page.getByRole("textbox", {
    name: "Nachricht",
    exact: true,
  });
  const shortForm = shortInput.locator("xpath=ancestor::form");
  await expect(
    shortForm.getByRole("img", { name: "clipboard.png" }),
  ).toHaveCount(0);
  await shortInput.fill("Kurzchatentwurf");
  await shortForm.locator('input[type="file"]').setInputFiles({
    name: "kurzchat.bin",
    mimeType: "application/octet-stream",
    buffer: Buffer.alloc(6 * 1024 * 1024, 17),
  });
  await expect(
    shortForm.getByText("kurzchat.bin", { exact: true }),
  ).toBeVisible();
  await expect(
    shortForm.getByText("Anhänge werden gespeichert …"),
  ).toBeHidden();
  await page.reload();
  await expect(shortInput).toHaveValue("Kurzchatentwurf");
  await expect(
    shortForm.getByText("kurzchat.bin", { exact: true }),
  ).toBeVisible();

  await expect(
    shortForm.getByText("BIN · 6 MiB", { exact: true }),
  ).toBeVisible();
  await page.goto(projectURL);
  await expect(input).toHaveValue("Projektentwurf mit Bild");
  await expect(
    form.getByRole("img", { name: "clipboard.png" }),
  ).toHaveAttribute("src", /^blob:/);
  await expect(form.getByText("entfernen.txt", { exact: true })).toHaveCount(0);
  await expect(form.getByText("kurzchat.bin", { exact: true })).toHaveCount(0);
  expect(uploads).toEqual({});

  await input.press("Enter");
  await expect.poll(() => submissions.length).toBe(1);
  expect(uploads).toEqual({
    "clipboard.png": Buffer.from(onePixelPNG, "base64"),
  });
  expect(submissions[0].text).toBe("Projektentwurf mit Bild");
  await expect(input).toHaveValue("");
  await page.reload();
  await expect(
    form.getByRole("list", { name: "Anhänge", exact: true }),
  ).toHaveCount(0);
});

test("large paste becomes removable text attachment; oversized files never upload", async ({
  page,
}) => {
  const { form, input } = await setup(page);
  await input.fill("Keep my draft");
  await paste(page, "pasted code\n".repeat(220));
  await expect(
    form.getByText("eingefuegter-text.txt", { exact: true }),
  ).toBeVisible();
  await expect(input).toHaveValue("Keep my draft");
  await form
    .getByRole("button", { name: "eingefuegter-text.txt", exact: true })
    .click();
  const preview = page.getByRole("dialog", { name: "eingefuegter-text.txt" });
  await expect(preview.locator("pre")).toHaveText("pasted code\n".repeat(220));
  await page.keyboard.press("Escape");
  await expect(preview).toHaveCount(0);
  await form
    .getByRole("button", { name: "Anhang entfernen: eingefuegter-text.txt" })
    .click();
  await expect(
    form.getByRole("list", { name: "Anhänge", exact: true }),
  ).toHaveCount(0);
  await form.locator('input[type="file"]').setInputFiles({
    name: "too-big.bin",
    mimeType: "application/octet-stream",
    buffer: Buffer.alloc(MAX_ATTACHMENT_BYTES + 1),
  });
  await expect(
    form.getByText("Eine Datei darf höchstens 25 MiB groß sein.", {
      exact: true,
    }),
  ).toBeVisible();
  await expect(input).toHaveValue("Keep my draft");
});

test("failed upload preserves draft and retries with the same stable attachment ID", async ({
  page,
}) => {
  const { form, input, submissions } = await setup(page);
  const ids: string[] = [];
  await page.route("**/attachments/**", (route) => {
    const url = new URL(route.request().url());
    const id = url.pathname.split("/").at(-1)!;
    ids.push(id);
    return ids.length === 1
      ? route.fulfill({ status: 503, json: { message: "Try again" } })
      : route.fulfill({
          json: {
            id,
            name: "empty.txt",
            mimeType: "text/plain",
            size: 0,
            path: `/tmp/zentrale/attachments/${id}/empty.txt`,
            machineId: "vm",
          },
        });
  });
  await input.fill("Retain me");
  await form.locator('input[type="file"]').setInputFiles({
    name: "empty.txt",
    mimeType: "text/plain",
    buffer: Buffer.alloc(0),
  });
  await input.press("Enter");
  await expect(
    form.getByText("Upload HTTP 503: Try again", { exact: true }),
  ).toBeVisible();
  await expect(input).toHaveValue("Retain me");
  expect(submissions).toHaveLength(0);
  await page.reload();
  await expect(input).toHaveValue("Retain me");
  await expect(form.getByText("empty.txt", { exact: true })).toBeVisible();
  await input.press("Enter");
  await expect.poll(() => submissions.length).toBe(1);
  expect(ids).toHaveLength(2);
  expect(ids[1]).toBe(ids[0]);
  await expect(input).toHaveValue("");
});

test("canceling an upload retains files and text and never submits a partial message", async ({
  page,
}) => {
  const { form, input, submissions } = await setup(page);
  let uploads = 0;
  let release!: () => void;
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route("**/attachments/**", async (route) => {
    uploads++;
    if (uploads === 1) {
      await held;
      await route.abort().catch(() => {});
      return;
    }
    const id = new URL(route.request().url()).pathname.split("/").at(-1)!;
    await route.fulfill({
      json: {
        id,
        name: "retained.txt",
        mimeType: "text/plain",
        size: 4,
        path: `/tmp/zentrale/attachments/${id}/retained.txt`,
        machineId: "vm",
      },
    });
  });
  await input.fill("Keep text while canceled");
  await form.locator('input[type="file"]').setInputFiles({
    name: "retained.txt",
    mimeType: "text/plain",
    buffer: Buffer.from("data"),
  });
  await input.press("Enter");
  await expect(
    form.getByRole("button", { name: "Upload abbrechen", exact: true }),
  ).toBeVisible();
  await expect.poll(() => uploads).toBe(1);
  await form
    .getByRole("button", { name: "Upload abbrechen", exact: true })
    .click();
  release();
  await expect(
    form.getByText(
      "Upload abgebrochen. Entwurf und Anhänge bleiben erhalten.",
      { exact: true },
    ),
  ).toBeVisible();
  await expect(input).toHaveValue("Keep text while canceled");
  await expect(form.getByText("retained.txt", { exact: true })).toBeVisible();
  expect(submissions).toHaveLength(0);
  await input.press("Enter");
  await expect.poll(() => submissions.length).toBe(1);
  expect(submissions[0].text).toBe("Keep text while canceled");
  expect(submissions[0].attachmentIds).toHaveLength(1);
});

test("attachment count is bounded without discarding an existing draft", async ({
  page,
}) => {
  const { form, input } = await setup(page);
  await input.fill("Keep this text");
  const file = (n: number) => ({
    name: `file-${n}.txt`,
    mimeType: "text/plain",
    buffer: Buffer.from("x"),
  });
  await form
    .locator('input[type="file"]')
    .setInputFiles(Array.from({ length: 30 }, (_, n) => file(n + 1)));
  await expect(
    form
      .getByRole("list", { name: "Anhänge", exact: true })
      .getByRole("listitem"),
  ).toHaveCount(30);
  await form.locator('input[type="file"]').setInputFiles(file(31));
  await expect(
    form.getByText("Höchstens 30 Anhänge pro Nachricht.", { exact: true }),
  ).toBeVisible();
  await expect(
    form
      .getByRole("list", { name: "Anhänge", exact: true })
      .getByRole("listitem"),
  ).toHaveCount(30);
  await expect(input).toHaveValue("Keep this text");
});
