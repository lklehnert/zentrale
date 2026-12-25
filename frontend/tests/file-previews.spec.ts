import { expect, test, type Page } from "@playwright/test";
import { strFromU8, strToU8, unzipSync, zipSync } from "fflate";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import type { Message } from "../src/generated";
import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";
import { installPushFixture } from "./fixtures/push-fixture";
import { adminStatus, agent, config, transcript } from "./fixtures/visual-data";

const chat = {
  ...agent,
  id: "file-preview-chat",
  projectId: "",
  status: "idle",
};
const pixel = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jKLsAAAAASUVORK5CYII=",
  "base64",
);

function attachment(id: string, name: string, mimeType: string, size: number) {
  return {
    id,
    agentId: chat.id,
    projectId: "",
    name,
    mimeType,
    size,
    path: "",
    machineId: "",
  };
}

async function openChat(
  page: Page,
  files: Message["attachments"],
  output?: Message["attachments"][number],
  answer?: Pick<Message, "content" | "attachments">,
) {
  await page.addInitScript(() => {
    if (window === top) localStorage.setItem("zentrale-locale", "de");
  });
  const user: Message = {
    ...transcript.messages[0],
    id: "user-files",
    lineageId: "user-files",
    agentId: chat.id,
    role: "user",
    content: "Bitte bearbeite diese Datei.",
    toolCommand: null,
    toolName: "",
    callId: "",
    change: null,
    changes: [],
    activities: [],
    attachments: files,
  };
  const messages = [user];
  if (output) {
    messages.push({
      ...user,
      id: "file-call",
      role: "assistant",
      content: "",
      attachments: [],
      wire: JSON.stringify({
        type: "function_call",
        call_id: "file-call",
        name: "deliver_file",
        arguments: JSON.stringify({ path: output.name }),
      }),
    });
    messages.push({
      ...user,
      id: "file-output",
      role: "tool",
      callId: "file-call",
      toolName: "deliver_file",
      content: JSON.stringify({ result: { attachment: output } }),
      wire: "",
      attachments: [output],
    });
  }
  if (answer)
    messages.push({
      ...user,
      ...answer,
      role: "assistant",
      id: "answer",
      wire: "",
    });
  messages.forEach((message, index) => {
    message.createdAt = new Date(
      Date.UTC(2026, 0, 1, 0, 0, index),
    ).toISOString();
  });
  const resolve = (query: string) => {
    if (query.includes("status{")) return { status: adminStatus };
    if (query.includes("shortChatModelOptions"))
      return { shortChatModelOptions: { presets: [], defaults: {} } };
    if (query.includes("shortChat(")) return { shortChat: chat };
    if (isTranscriptQuery(query))
      return bootstrapData(
        query,
        { ...transcript, agent: chat, messages },
        { agents: [chat] },
      );
    return config;
  };
  await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    const { query } = route.request().postDataJSON();
    await route.fulfill({ json: { data: resolve(query) } });
  });
  await page.goto(`/#/chats/${chat.id}`);
}

test("chat links open only this conversation’s files and resolve nested paths", async ({
  page,
}) => {
  const paths: string[] = [];
  await page.route("**/workspace-file/**", (route) => {
    const url = new URL(route.request().url());
    expect(url.pathname).toBe("/workspace-file/chat/" + chat.id);
    expect([...url.searchParams.keys()]).toEqual(["path", "preview"]);
    const path = url.searchParams.get("path")!;
    paths.push(path);
    return route.fulfill({
      body:
        path === "docs/Übersicht #2.md"
          ? "[Ergebnis](../out.txt)"
          : "Textdatei im Chat",
    });
  });
  await openChat(page, [], undefined, {
    content:
      "[Anleitung](/home/zentrale/project/docs/%C3%9Cbersicht%20%232.md) [Anderer Chat](/workspace-file/chat/other?path=test) [Geheim](%2e%2e/private) [Scratch](/tmp/zentrale/test)",
    attachments: [],
  });
  const guide = page.getByRole("link", { name: "Anleitung", exact: true });
  await expect(guide).toHaveAttribute(
    "href",
    "/workspace-file/chat/" + chat.id + "?path=docs%2F%C3%9Cbersicht+%232.md",
  );
  await expect(
    page.getByRole("link", { name: /Anderer Chat|Geheim|Scratch/ }),
  ).toHaveCount(0);
  expect(paths).toEqual([]);
  await guide.click();
  await page.getByRole("link", { name: "Ergebnis", exact: true }).click();
  await expect(page.getByRole("dialog").last()).toContainText(
    "Textdatei im Chat",
  );
  expect(paths).toEqual(["docs/Übersicht #2.md", "out.txt"]);
});

test("delivered JSON uses Monaco and keeps the original download", async ({
  page,
}) => {
  const body = '{"name": "Zentrale", "version": 1}\n';
  const file = attachment(
    "settings",
    "config.json",
    "application/json",
    body.length,
  );
  const url = `/attachments/${chat.id}/${file.id}?download=1`;
  await page.route(`**${url}`, (route) =>
    route.fulfill({ contentType: "application/octet-stream", body }),
  );
  await openChat(page, [], file, {
    content: `[Konfiguration](${url})`,
    attachments: [],
  });
  await page.getByRole("link", { name: "Konfiguration", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: file.name });
  const editor = dialog.locator('[data-mode-id="json"]');
  await expect(editor.locator(".view-line").first()).toContainText("Zentrale");
  await expect
    .poll(() =>
      editor
        .locator(".view-line span[class^=mtk]")
        .evaluateAll(
          (tokens) =>
            new Set(tokens.map((token) => getComputedStyle(token).color)).size,
        ),
    )
    .toBeGreaterThan(1);
  const download = dialog.getByRole("link", { name: "Herunterladen" });
  await expect(download).toHaveAttribute("href", url);
  await expect(download).toHaveAttribute("download", file.name);
});

test("source attachments stay readable if the editor cannot load", async ({
  page,
}) => {
  const body = "const answer = 42;";
  const file = attachment("code", "index.js", "text/plain", body.length);
  await page.route("**/assets/monaco-runtime-*.js", (route) => route.abort());
  await page.route(`**/attachments/${chat.id}/${file.id}?download=1`, (route) =>
    route.fulfill({ body }),
  );
  await openChat(page, [file]);
  await page.getByRole("button", { name: file.name, exact: true }).click();
  const dialog = page.getByRole("dialog", { name: file.name });
  await expect(dialog.locator("pre")).toHaveText(body);
  await expect(
    dialog.getByRole("link", { name: "Herunterladen" }),
  ).toBeVisible();
});

test("delivered files open from model links and cards without navigating away", async ({
  page,
}) => {
  const report = attachment(
    "delivered-report",
    "Ergebnis.md",
    "text/plain",
    1536,
  );
  const url = `/attachments/${chat.id}/${report.id}?download=1`;
  const external = `https://example.test${url}`;
  const bytes = Buffer.from("# Ergebnis\n\nUmsatz im Dezember");
  await page.route(
    (request) => request.pathname === url.split("?")[0],
    (route) => {
      expect(route.request().url().endsWith(url)).toBe(true);
      return route.fulfill({
        contentType: "application/octet-stream",
        body: bytes,
      });
    },
  );
  await openChat(page, [], report, {
    content: `Hier ist [dein Bericht](${url}). [Extern](${external})`,
    attachments: [],
  });
  const answer = page.locator('[data-message-id="answer"]');
  const link = answer.getByRole("link", { name: "dein Bericht" });
  await expect(link).toHaveAttribute("href", url);
  await expect(answer.getByRole("link", { name: "Extern" })).toHaveAttribute(
    "href",
    external,
  );
  await expect(answer.getByRole("link", { name: "Extern" })).toHaveAttribute(
    "target",
    "_blank",
  );
  await expect(page.getByText("MD · 1,5 KiB")).toBeVisible();
  const preview = page.getByRole("dialog", { name: report.name });
  for (const control of [
    link,
    page.getByRole("button", { name: report.name, exact: true }),
  ]) {
    await control.click();
    await expect(
      preview.getByRole("heading", { name: "Ergebnis", exact: true }),
    ).toBeVisible();
    await expect(
      preview.getByRole("link", { name: "Herunterladen" }),
    ).toHaveAttribute("download", report.name);
    await page.keyboard.press("Escape");
    await expect(preview).toHaveCount(0);
  }
  for (const surface of [
    answer,
    page.getByRole("list", { name: "Anhänge", exact: true }),
  ]) {
    const button = surface.getByRole("button", {
      name: "Herunterladen: Ergebnis.md",
    });
    await expect(button).toHaveText("");
    const saving = page.waitForEvent("download");
    await button.click();
    const saved = await saving;
    expect(saved.suggestedFilename()).toBe(report.name);
    expect(await readFile(await saved.path())).toEqual(bytes);
    await expect(preview).toHaveCount(0);
  }
});

test("assistant files without accompanying text keep their names and actions on mobile", async ({
  page,
}) => {
  await page.setViewportSize({ width: 360, height: 800 });
  const name = "Quartalsbericht-" + "2026-".repeat(12) + "final.zip";
  await openChat(page, [], undefined, {
    content: "",
    attachments: [attachment("data", name, "application/zip", 2048)],
  });
  const card = page.locator('[data-message-id="answer"]').getByRole("listitem");
  await expect(card.getByText(name)).toBeVisible();
  await expect(card.getByText("ZIP · 2 KiB")).toBeVisible();
  await expect(card.getByRole("link")).toHaveAttribute("download", name);
  await expect(
    card.getByRole("button", { name: `Herunterladen: ${name}` }),
  ).toBeVisible();
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth),
  ).toBeLessThanOrEqual(360);
});

test("an image attachment opens in a fullscreen dialog with centered loading", async ({
  page,
  context,
}) => {
  let releaseImage!: () => void;
  const image = new Promise<void>((resolve) => {
    releaseImage = resolve;
  });
  await page.route(`**/attachments/${chat.id}/picture`, async (route) => {
    await image;
    await route.fulfill({ contentType: "image/png", body: pixel });
  });
  await openChat(page, [
    attachment("picture", "bild.png", "image/png", pixel.length),
  ]);

  await page.getByRole("button", { name: "Bild öffnen: bild.png" }).click();
  const preview = page.getByRole("dialog", { name: "bild.png" });
  const loading = preview.getByRole("status");
  try {
    await expect(loading).toHaveText("Datei wird geladen …");
    const close = preview.getByRole("button", { name: "Schließen" });
    await expect(close).toHaveText("");
    await expect(close).toHaveAttribute("title", "Schließen");
    const viewport = (await loading.boundingBox())!;
    const spinner = (await loading
      .locator("[data-slot=spinner]")
      .boundingBox())!;
    expect(
      Math.abs(viewport.x + viewport.width / 2 - spinner.x - spinner.width / 2),
    ).toBeLessThan(2);
    expect(
      Math.abs(
        viewport.y + viewport.height / 2 - spinner.y - spinner.height / 2,
      ),
    ).toBeLessThan(2);
  } finally {
    releaseImage();
  }
  await expect(preview.getByRole("img", { name: "bild.png" })).toBeVisible();
  await expect(loading).toHaveCount(0);
  expect(context.pages()).toHaveLength(1);
  await page.keyboard.press("Escape");
  await expect(preview).toHaveCount(0);
});

const fixtureDirectory = process.env.ZENTRALE_OFFICE_FIXTURES;

test("the XLSX preview stages distinct cell values for EuroOffice", async ({
  page,
}) => {
  const sheet = "xl/worksheets/contact-list.xml";
  const spreadsheet =
    "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
  const bytes = Buffer.from(
    zipSync({
      "[Content_Types].xml": strToU8(
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>',
      ),
      "xl/_rels/workbook.xml.rels": strToU8(
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="/xl/worksheets/contact-list.xml"/></Relationships>',
      ),
      [sheet]: strToU8(
        `<worksheet xmlns="${spreadsheet}"><sheetData><row r="3"><c r="A3" t="inlineStr"><is><t>Firma</t></is></c><c r="B3" s="1" t="n"/><c r="C3" s="1" t="inlineStr"><is><t>Beispiel &amp; Sohn</t></is></c><c r="D3" t="inlineStr"><is><t>01234</t></is></c></row></sheetData></worksheet>`,
      ),
      "xl/styles.xml": strToU8(`<styleSheet xmlns="${spreadsheet}"/>`),
    }),
  );
  await page.route("**/office/VERSION", (route) =>
    route.fulfill({ contentType: "text/plain", body: "" }),
  );
  await page.route("**/office/web-apps/**", (route) =>
    route.fulfill({ contentType: "text/html", body: "<!doctype html>" }),
  );
  await page.route("**/office/x2t/preview-worker.js", (route) =>
    route.fulfill({
      contentType: "text/javascript",
      body: "self.onmessage = () => {};",
    }),
  );
  await page.route("**/office/x2t/x2t.wasm", (route) =>
    route.fulfill({
      contentType: "application/wasm",
      body: Buffer.from([0, 97, 115, 109, 1, 0, 0, 0]),
    }),
  );
  await page.addInitScript(() => {
    const send = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, options) {
      if (message.extension === "xlsx") {
        Object.assign(window, {
          previewBytes: Array.from(new Uint8Array(message.bytes)),
        });
      }
      Reflect.apply(send, this, [message, options]);
    };
  });
  await page.route(
    (url) => url.pathname === `/attachments/${chat.id}/workbook`,
    (route) =>
      route.fulfill({ contentType: "application/octet-stream", body: bytes }),
  );
  await openChat(page, [
    attachment(
      "workbook",
      "mappe.xlsx",
      "application/octet-stream",
      bytes.length,
    ),
  ]);
  await page.getByRole("button", { name: "mappe.xlsx", exact: true }).click();
  const preview = page.getByRole("dialog", { name: "mappe.xlsx" });
  await expect(
    preview.getByRole("status").locator("[data-slot=spinner]"),
  ).toBeVisible();
  await expect(preview.getByRole("link", { name: "Herunterladen" })).toHaveText(
    "",
  );
  const conversion = await page.waitForFunction(
    () => (window as Window & { previewBytes?: number[] }).previewBytes,
    undefined,
    { timeout: 10_000 },
  );
  const parts = unzipSync(Uint8Array.from((await conversion.jsonValue())!));
  const worksheet = strFromU8(parts[sheet]);
  expect(worksheet).toContain('<c r="A3" t="s"><v>0</v></c>');
  expect(worksheet).toContain('<c r="B3" s="1" t="n"/>');
  expect(worksheet).toContain('<c r="C3" s="1" t="s"><v>1</v></c>');
  expect(worksheet).toContain('<c r="D3" t="s"><v>2</v></c>');
  expect(strFromU8(parts["xl/sharedStrings.xml"])).toContain(
    "<si><t>Firma</t></si><si><t>Beispiel &amp; Sohn</t></si><si><t>01234</t></si>",
  );
  expect(strFromU8(parts["xl/styles.xml"])).toBe(
    `<styleSheet xmlns="${spreadsheet}"/>`,
  );

  await preview.getByRole("button", { name: "Schließen" }).click();
  await page.evaluate(() => Reflect.deleteProperty(window, "previewBytes"));
  const uploads: string[] = [];
  page.on("request", (request) => {
    if (request.url().includes("/attachments/")) uploads.push(request.url());
  });
  await page.locator('input[type="file"]').setInputFiles({
    name: "Entwurf.xlsx",
    mimeType:
      "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    buffer: bytes,
  });
  await page.getByRole("button", { name: "Entwurf.xlsx", exact: true }).click();
  const draft = page.getByRole("dialog", { name: "Entwurf.xlsx" });
  await expect(
    draft.getByRole("link", { name: "Herunterladen" }),
  ).toHaveAttribute("href", /^blob:/);
  const local = await page.waitForFunction(
    () => (window as Window & { previewBytes?: number[] }).previewBytes,
    undefined,
    { timeout: 10_000 },
  );
  expect(
    strFromU8(unzipSync(Uint8Array.from((await local.jsonValue())!))[sheet]),
  ).toBe(worksheet);
  expect(uploads).toEqual([]);
});

test("versioned Office assets are reused from the browser cache after a reload", async ({
  page,
}) => {
  test.skip(!fixtureDirectory, "Office assets are required.");
  await page.goto("/office/VERSION");
  const version = (await page.locator("body").innerText()).trim();
  expect(version).toMatch(/^[0-9a-f]{20}$/);
  const asset = `/office/${version}/x2t/x2t.js`;
  const load = () =>
    page.evaluate(async (path) => {
      const response = await fetch(path);
      if (!response.ok) throw new Error(`Asset returned ${response.status}`);
      await response.arrayBuffer();
      const url = new URL(path, location.href).href;
      return (
        performance.getEntriesByName(url).at(-1) as PerformanceResourceTiming
      ).transferSize;
    }, asset);
  expect(await load()).toBeGreaterThan(0);
  await page.reload();
  expect(await load()).toBe(0);
});

for (const extension of ["xlsx", "docx", "pptx"]) {
  test(`renders ${extension} locally, including a delivered file`, async ({
    page,
    baseURL,
  }) => {
    test.skip(
      !fixtureDirectory,
      "Set ZENTRALE_OFFICE_FIXTURES to a directory with sample XLSX, DOCX and PPTX files.",
    );
    if (extension === "xlsx") await page.emulateMedia({ colorScheme: "light" });
    const bytes = await readFile(
      join(fixtureDirectory!, `sample.${extension}`),
    );
    const input = attachment(
      "file-input",
      `eingabe.${extension}`,
      "application/octet-stream",
      bytes.length,
    );
    const output = attachment(
      "delivered-output",
      `ergebnis.${extension}`,
      "application/octet-stream",
      bytes.length,
    );
    const outside: string[] = [];
    const wasmRequests: string[] = [];
    let downloads = 0;
    let converterStarts = 0;
    page.on("request", (request) => {
      const path = new URL(request.url()).pathname;
      if (path.endsWith("/x2t/preview-worker.js")) converterStarts++;
      if (path.endsWith("/x2t.wasm") || path.endsWith("/fonts.wasm"))
        wasmRequests.push(path.split("/").at(-1)!);
      if (
        request.url().startsWith("http") &&
        new URL(request.url()).origin !== new URL(baseURL!).origin
      )
        outside.push(request.url());
    });
    await page.route(`**/attachments/${chat.id}/*`, (route) => {
      downloads++;
      return route.fulfill({
        contentType: "application/octet-stream",
        headers: { "content-disposition": "attachment" },
        body: bytes,
      });
    });
    await openChat(page, [input], output);

    let firstFrame;
    if (extension === "xlsx") {
      const open = page.getByRole("button", { name: input.name, exact: true });
      const converterModule = page.waitForResponse((response) =>
        new URL(response.url()).pathname.endsWith("/x2t/x2t.wasm"),
      );
      await open.click();
      const preview = page.getByRole("dialog", { name: input.name });
      await expect(preview.locator("iframe")).toBeVisible({ timeout: 30_000 });
      const module = await converterModule;
      expect(module.url()).toMatch(/\/office\/[0-9a-f]{20}\/x2t\/x2t\.wasm$/);
      expect(module.headers()["content-encoding"]).toBe("gzip");
      expect(module.headers()["cache-control"]).toContain("immutable");
      await expect(
        preview
          .frameLocator("iframe")
          .locator('[role="tabpanel"][data-tab="view"]'),
      ).toBeVisible();
      await expect(
        preview
          .frameLocator("iframe")
          .getByText("Actual workbook", { exact: true })
          .filter({ visible: true })
          .first(),
      ).toBeVisible();
      const initialLoad = { downloads, converterStarts };
      expect(initialLoad).toEqual({ downloads: 1, converterStarts: 1 });
      firstFrame = await (
        await preview.locator("iframe").elementHandle()
      ).contentFrame();
      await preview.getByRole("button", { name: "Schließen" }).click();
      await expect(preview).not.toBeVisible();
      await open.click();
      await expect(preview.locator("iframe")).toBeVisible();
      expect({ downloads, converterStarts }).toEqual(initialLoad);
      await page.keyboard.press("Escape");
      await expect(preview).not.toBeVisible();
    }
    const spare = page.locator('iframe[title="Euro-Office"]');
    const warmFrame =
      extension === "xlsx"
        ? await (await spare.elementHandle()).contentFrame()
        : null;
    await page.getByRole("button", { name: output.name, exact: true }).click();
    const preview = page.getByRole("dialog", { name: output.name });
    await expect(preview.locator("iframe")).toBeVisible({ timeout: 30_000 });
    await expect(preview.locator("iframe")).toHaveAttribute(
      "sandbox",
      "allow-scripts",
    );
    const download = page.waitForEvent("download");
    await preview.getByRole("link", { name: "Herunterladen" }).click();
    expect((await download).suggestedFilename()).toBe(output.name);
    if (extension === "xlsx") {
      expect(
        await (await preview.locator("iframe").elementHandle()).contentFrame(),
      ).toBe(warmFrame);
      const canvas = preview.frameLocator("iframe").locator("#ws-canvas");
      const headers = await canvas.evaluate((element: HTMLCanvasElement) => {
        const context = element.getContext("2d")!;
        return [
          [...context.getImageData(77, 10, 1, 1).data],
          [...context.getImageData(10, 95, 1, 1).data],
        ];
      });
      for (const [r, g, b, alpha] of headers) {
        expect(alpha).toBe(255);
        expect(r + g + b).toBeGreaterThan(0);
      }
      await preview.getByRole("button", { name: "Schließen" }).click();
      const beforeReopen = { downloads, converterStarts };
      await page.getByRole("button", { name: input.name, exact: true }).click();
      const reopened = page.getByRole("dialog", { name: input.name });
      await expect(reopened.locator("iframe")).toBeVisible();
      expect(
        await (await reopened.locator("iframe").elementHandle()).contentFrame(),
      ).toBe(firstFrame);
      expect({ downloads, converterStarts }).toEqual(beforeReopen);
      expect([...wasmRequests].sort()).toEqual(["fonts.wasm", "x2t.wasm"]);
      await expect
        .poll(() =>
          page.evaluate(async () => {
            const cache = await caches.open("zentrale-office-wasm");
            return (await cache.keys()).length;
          }),
        )
        .toBe(2);
      await page.reload();
      await page.getByRole("button", { name: input.name, exact: true }).click();
      await expect(reopened.locator("iframe")).toBeVisible({ timeout: 30_000 });
      expect([...wasmRequests].sort()).toEqual(["fonts.wasm", "x2t.wasm"]);
    }
    expect(outside).toEqual([]);
  });
}
