import { expect, test } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { join } from "node:path";

import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";
import { installPushFixture } from "./fixtures/push-fixture";
import {
  agent,
  agents,
  config,
  project,
  transcript,
} from "./fixtures/visual-data";

test("workspace line references keep Markdown images and scroll to the requested line", async ({
  page,
}) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await page.emulateMedia({ colorScheme: "light" });
  const resolve = (query: string) => {
    if (query.includes("status{"))
      return { status: { authenticated: true, needsSetup: false } };
    if (isTranscriptQuery(query))
      return bootstrapData(query, {
        ...transcript,
        messages: [
          {
            ...transcript.messages[0],
            id: "line-links",
            role: "assistant",
            content: "[README.md:11](README.md:11) · [README](README.md)",
            wire: "",
          },
        ],
      });
    if (query.includes("agents:conversations(workspaceId:"))
      return { project, agents };
    return config;
  };
  await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    await route.fulfill({
      json: { data: resolve(route.request().postDataJSON().query) },
    });
  });
  const readme = [
    ...Array(9).fill("Ein längerer Satz im README. ".repeat(9)),
    "",
    "# Ziel in Zeile 11",
    "",
    "![Bauteil](/home/zentrale/project/images/teil.svg)",
    "",
    "![Relatives Bauteil](images/teil.svg)",
    "",
    "[Notizen](/home/zentrale/project/docs/notes.txt#L45)",
    "",
    "[Berechnung](src/preise.py#L75)",
  ].join("\r\n");
  const notes = Array.from(
    { length: 60 },
    (_, index) => `Notiz ${index + 1}`,
  ).join("\n");
  const source = Array.from({ length: 100 }, (_, index) =>
    index === 74 ? "def preis(menge: int) -> float:" : `# Zeile ${index + 1}`,
  ).join("\r\n");
  await page.route("**/workspace-file/**", (route) => {
    const query = new URL(route.request().url()).searchParams;
    const path = query.get("path");
    if (path === "README.md") return route.fulfill({ body: readme });
    if (path === "docs/notes.txt") return route.fulfill({ body: notes });
    if (path === "src/preise.py") {
      expect(query.get("preview")).toBe("text");
      return route.fulfill({ body: source });
    }
    if (path === "images/teil.svg") {
      expect(query.get("preview")).toBe("image");
      return route.fulfill({
        contentType: "image/svg+xml",
        headers: {
          "Content-Disposition": 'attachment; filename="teil.svg"',
          "Content-Security-Policy": "sandbox; default-src 'none'",
        },
        body: '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="30"><rect width="80" height="30" fill="blue"/></svg>',
      });
    }
    return route.fulfill({ status: 404 });
  });

  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  const link = page.getByRole("link", { name: "README.md:11", exact: true });
  await expect(link).toHaveAttribute(
    "href",
    `/workspace-file/${project.id}?agent=${agent.id}&path=README.md`,
  );
  // Only the document link has a download action. Line references stay compact.
  const saving = page.waitForEvent("download");
  await page.getByRole("button", { name: "Herunterladen: README.md" }).click();
  const file = await saving;
  expect(file.suggestedFilename()).toBe("README.md");
  expect(await readFile(await file.path(), "utf8")).toBe(readme);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await link.click();
  const guide = page.getByRole("dialog", { name: "README.md" });
  const line = guide.locator('[data-line="11"]');
  await expect(
    line.getByRole("heading", { name: "Ziel in Zeile 11" }),
  ).toBeVisible();
  await expect(line).toBeInViewport();
  await expect(guide).toHaveCSS("background-color", "oklch(1 0 0)");
  for (const name of ["Bauteil", "Relatives Bauteil"]) {
    const image = guide.locator(`img[alt="${name}"]`);
    await expect(image).toHaveJSProperty("naturalWidth", 80);
  }
  await page.keyboard.press("Escape");

  await page.getByRole("link", { name: "README", exact: true }).click();
  await expect(
    guide.getByRole("heading", { name: "Ziel in Zeile 11" }),
  ).toBeVisible();
  await guide.getByRole("link", { name: "Notizen" }).click();
  const notesLine = page
    .getByRole("dialog", { name: "notes.txt" })
    .locator('mark[data-line="45"]');
  await expect(notesLine).toHaveText("Notiz 45");
  await expect(notesLine).toBeInViewport();
  await expect(page.getByRole("dialog", { name: "notes.txt" })).toHaveCSS(
    "background-color",
    "oklch(1 0 0)",
  );
  await page.keyboard.press("Escape");
  expect(
    await page.evaluate(() =>
      performance
        .getEntriesByType("resource")
        .some((entry) => entry.name.includes("monaco-runtime")),
    ),
  ).toBe(false);

  await guide.getByRole("link", { name: "Berechnung" }).click();
  const code = page.getByRole("dialog", { name: "preise.py" });
  const editor = code.locator(".monaco-editor");
  await expect(code.locator('[data-mode-id="python"]')).toBeVisible();
  const target = editor.locator(".view-line").filter({ hasText: "preis" });
  await expect(target).toBeInViewport();
  await expect(
    editor.locator(".view-overlays .bg-accent-soft"),
  ).toBeInViewport();
  await expect
    .poll(() =>
      target
        .locator("span[class^=mtk]")
        .evaluateAll(
          (tokens) =>
            new Set(tokens.map((token) => getComputedStyle(token).color)).size,
        ),
    )
    .toBeGreaterThan(1);
  const input = editor.locator("textarea").first();
  await expect(input).toHaveJSProperty("readOnly", true);
  await target.click();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.press("Backspace");
  await expect(target).toBeInViewport();
  await page.keyboard.press("ControlOrMeta+f");
  await expect(
    code.getByRole("textbox", { name: "Suchen", exact: true }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await code.getByRole("button", { name: "Zurück" }).click();
  await expect(guide).toBeVisible();
});

test("absolute guest scratch Markdown and its relative links open in the preview", async ({
  page,
}) => {
  const resolve = (query: string) => {
    if (query.includes("status{"))
      return { status: { authenticated: true, needsSetup: false } };
    if (isTranscriptQuery(query))
      return bootstrapData(query, {
        ...transcript,
        messages: [
          {
            ...transcript.messages[0],
            id: "markdown-link",
            role: "assistant",
            content: "[Markdown preview](/tmp/zentrale/report/wrapping.md)",
            wire: "",
          },
        ],
      });
    if (query.includes("agents:conversations(workspaceId:"))
      return { project, agents };
    return config;
  };
  await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    await route.fulfill({
      json: { data: resolve(route.request().postDataJSON().query) },
    });
  });
  await page.route("**/workspace-file/**", (route) => {
    const path = new URL(route.request().url()).searchParams.get("path");
    if (path === "/tmp/zentrale/report/local notes.txt")
      return route.fulfill({ body: "Same guest scratch directory." });
    if (path !== "/tmp/zentrale/report/wrapping.md")
      return route.fulfill({ status: 404 });
    return route.fulfill({
      body:
        "[FreeHand](https://microsoft.github.io/FreeHand/) gives the model a\nshell and memory.\n\n" +
        "Two trailing spaces.  \nA backslash.\\\nA third line.\n\n" +
        "[Notes](local%20notes.txt) · [Readme](/home/zentrale/project/README.md)",
    });
  });

  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  await page.getByRole("link", { name: "Markdown preview" }).click();

  const preview = page.getByRole("dialog", { name: "wrapping.md" });
  const prose = preview.locator("p").filter({ hasText: "gives the model a" });
  const explicitBreaks = preview
    .locator("p")
    .filter({ hasText: "Two trailing spaces." });

  await expect(prose).toHaveJSProperty(
    "innerText",
    "FreeHand gives the model a shell and memory.",
  );
  await expect(explicitBreaks).toHaveJSProperty(
    "innerText",
    "Two trailing spaces.\nA backslash.\nA third line.",
  );
  await expect(
    preview.getByRole("link", { name: "Readme", exact: true }),
  ).toHaveAttribute(
    "href",
    `/workspace-file/${project.id}?agent=${agent.id}&path=README.md`,
  );
  await preview.getByRole("link", { name: "Notes", exact: true }).click();
  await expect(
    page.getByRole("dialog", { name: "local notes.txt" }),
  ).toContainText("Same guest scratch directory.");
});

test("workspace Office links reuse a warmed editor and read the current file", async ({
  page,
}) => {
  const fixtures = process.env.ZENTRALE_OFFICE_FIXTURES;
  test.skip(!fixtures, "Office fixture directory is required.");
  const workbook = await readFile(join(fixtures!, "sample.xlsx"));
  const resolve = (query: string) => {
    if (query.includes("status{"))
      return { status: { authenticated: true, needsSetup: false } };
    if (isTranscriptQuery(query))
      return bootstrapData(query, {
        ...transcript,
        messages: [
          {
            ...transcript.messages[0],
            id: "office-link",
            role: "assistant",
            content: "[Anleitung](docs/guide.md)",
            wire: "",
          },
        ],
      });
    if (query.includes("agents:conversations(workspaceId:"))
      return { project, agents };
    return config;
  };
  await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    await route.fulfill({
      json: { data: resolve(route.request().postDataJSON().query) },
    });
  });
  let downloads = 0;
  await page.route("**/workspace-file/**", async (route) => {
    const query = new URL(route.request().url()).searchParams;
    if (query.get("path") === "docs/guide.md")
      return route.fulfill({ body: "# Anleitung\n\n[Tabelle](prices.xlsx)" });
    expect(query.get("path")).toBe("docs/prices.xlsx");
    expect(query.get("preview")).toBe("office");
    downloads++;
    return route.fulfill({
      contentType: "application/octet-stream",
      body: workbook,
    });
  });

  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  await page.getByRole("link", { name: "Anleitung" }).click();
  const guide = page.getByRole("dialog", { name: "guide.md" });
  const prices = guide.getByRole("link", { name: "Tabelle" });
  await prices.hover();
  const spare = page.locator('iframe[title="Euro-Office"]');
  await expect(spare).toHaveAttribute("src", /spreadsheeteditor/);
  const warmFrame = await (await spare.elementHandle()).contentFrame();
  expect(downloads).toBe(0);
  await prices.click();
  const preview = page.getByRole("dialog", { name: "prices.xlsx" });
  const frame = preview.locator("iframe");
  await expect(frame).toBeVisible({ timeout: 30_000 });
  expect(await (await frame.elementHandle()).contentFrame()).toBe(warmFrame);

  await preview.getByRole("button", { name: "Zurück" }).click();
  await expect(guide).toBeVisible();
  await prices.click();
  await expect(frame).toBeVisible({ timeout: 30_000 });
  expect(downloads).toBe(2);
  await page.keyboard.press("Escape");
  await expect(preview).not.toBeVisible();
  await expect(guide).toBeVisible();
});

function twoPagePDF() {
  const drawing = "0 0 0 rg 32 48 128 64 re f\n";
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 360 480] >>",
    "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << >> >>",
    "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << >> >>",
    `<< /Length ${drawing.length} >>\nstream\n${drawing}endstream`,
  ];
  let pdf = "%PDF-1.4\n";
  const offsets = objects.map((object, index) => {
    const offset = pdf.length;
    pdf += `${index + 1} 0 obj\n${object}\nendobj\n`;
    return `${String(offset).padStart(10, "0")} 00000 n \n`;
  });
  const xref = pdf.length;
  pdf += `xref\n0 6\n0000000000 65535 f \n${offsets.join("")}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(pdf, "ascii");
}

test("local PDFs open before upload and keep their original download name", async ({
  page,
}) => {
  const resolve = (query: string) => {
    if (query.includes("status{"))
      return { status: { authenticated: true, needsSetup: false } };
    if (isTranscriptQuery(query)) return bootstrapData(query, transcript);
    if (query.includes("agents:conversations(workspaceId:"))
      return { project, agents };
    return config;
  };
  await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    await route.fulfill({
      json: { data: resolve(route.request().postDataJSON().query) },
    });
  });
  const requests: string[] = [];
  page.on("request", (request) => {
    if (request.url().includes("/attachments/")) requests.push(request.url());
  });
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  const name = "Mein Bericht.pdf";
  await page.locator('input[type="file"]').setInputFiles({
    name,
    mimeType: "application/pdf",
    buffer: twoPagePDF(),
  });
  await page.getByRole("button", { name, exact: true }).click();
  const dialog = page.getByRole("dialog", { name });
  const viewer = dialog.frameLocator("iframe");
  await expect(
    viewer.locator('.page[data-page-number="1"] canvas').first(),
  ).toBeVisible();
  const saving = page.waitForEvent("download");
  await viewer.locator("#downloadButton").click();
  expect((await saving).suggestedFilename()).toBe(name);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  expect(requests).toEqual([]);
});

test("workspace documents open in a stack and use the conversation's file route", async ({
  page,
}) => {
  const workingAgent = { ...agent, status: "running" };
  let progress = {
    repositoryStep: "Receiving objects",
    repositoryPercent: 43,
    repositoryDetail: "1.72 GiB | 8.00 MiB/s",
  };
  const message = {
    ...transcript.messages[0],
    id: "workspace-links",
    role: "assistant",
    content:
      "[Anleitung](docs/guide.md) · [Extern](https://example.test/paper.pdf)",
    wire: "",
  };
  const resolve = (query: string) => {
    if (query.includes("status{"))
      return { status: { authenticated: true, needsSetup: false } };
    if (isTranscriptQuery(query))
      return bootstrapData(query, {
        ...transcript,
        agent: workingAgent,
        messages: [message],
        agentRunState: {
          agentId: agent.id,
          phase: "repository",
          ...progress,
          hostKey: {},
        },
      });
    if (query.includes("agents:conversations(workspaceId:"))
      return { project, agents };
    return config;
  };
  const push = await installPushFixture(page, resolve);
  await page.route("**/graphql", async (route) => {
    await route.fulfill({
      json: { data: resolve(route.request().postDataJSON().query) },
    });
  });
  const payload = Buffer.from([0, 255, 1, 2]);
  const pdf = twoPagePDF();
  let releasePDF!: () => void;
  const pendingPDF = new Promise<void>((resolve) => {
    releasePDF = resolve;
  });
  const requests: string[] = [];
  await page.route("**/workspace-file/**", async (route) => {
    const url = new URL(route.request().url());
    expect(url.pathname).toBe(`/workspace-file/${project.id}`);
    expect(url.searchParams.get("agent")).toBe(agent.id);
    const path = url.searchParams.get("path") ?? "";
    requests.push(path);
    const files: Record<string, string | Buffer> = {
      "docs/guide.md":
        "# Anleitung\n\n[Paper](../paper/main.pdf) · [Text](local%20notes.txt) · [Archiv](../data.zip)",
      "paper/main.pdf": pdf,
      "docs/local notes.txt": "Ein lokaler Text <ohne HTML>.",
      "data.zip": payload,
    };
    if (!(path in files)) return route.fulfill({ status: 404 });
    if (path === "paper/main.pdf") await pendingPDF;
    await route.fulfill({
      body: files[path],
      contentType: "application/octet-stream",
      headers: {
        "Content-Disposition": `attachment; filename="${path.split("/").at(-1)}"`,
      },
    });
  });

  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
  const repositoryStatus = page
    .getByRole("status")
    .filter({ hasText: "Repository wird vorbereitet" });
  await expect(repositoryStatus).toContainText(/\(43\s%\)/);
  await expect(repositoryStatus).toContainText(
    "Objekte werden empfangen · 1.72 GiB | 8.00 MiB/s",
  );
  progress = {
    repositoryStep: "Writing checkout data",
    repositoryPercent: -1,
    repositoryDetail: "203.38 MiB",
  };
  await push.push();
  await expect(repositoryStatus).toContainText(
    "Git schreibt Daten für den Checkout · 203.38 MiB",
  );
  await expect(page.getByRole("link", { name: "Extern" })).toHaveAttribute(
    "href",
    "https://example.test/paper.pdf",
  );
  await page.getByRole("link", { name: "Anleitung" }).click();
  const guide = page.getByRole("dialog", { name: "guide.md" });
  await expect(guide.getByRole("heading", { name: "Anleitung" })).toBeVisible();
  await guide.getByRole("link", { name: "Paper" }).click();
  const paper = page.getByRole("dialog", { name: "main.pdf" });
  const viewer = paper.frameLocator("iframe");
  try {
    await expect(paper.getByRole("status")).toHaveText("Datei wird geladen …");
    await expect(paper.getByRole("button", { name: "Zurück" })).toHaveText("");
  } finally {
    releasePDF();
  }
  const expectPaintedPage = async (number: number) => {
    const canvas = viewer
      .locator(`.page[data-page-number="${number}"] canvas`)
      .first();
    await expect
      .poll(async () => {
        if (!(await canvas.count())) return false;
        return canvas.evaluate((element: HTMLCanvasElement) => {
          const pixels = element
            .getContext("2d")
            ?.getImageData(0, 0, element.width, element.height).data;
          return pixels?.some(
            (value, index) =>
              index % 4 === 0 && value < 64 && pixels[index + 3] > 0,
          );
        });
      })
      .toBe(true);
  };
  await expectPaintedPage(1);
  await expect(paper.getByRole("status")).toHaveCount(0);
  await expect(viewer.locator("#zoomInButton")).toBeVisible();
  await expect(viewer.locator("#downloadButton")).toBeVisible();
  await viewer.locator("#next").click();
  await expect(viewer.locator("#pageNumber")).toHaveValue("2");
  await expectPaintedPage(2);
  const savingPDF = page.waitForEvent("download");
  await viewer.locator("#downloadButton").click();
  const savedPDF = await savingPDF;
  expect(savedPDF.suggestedFilename()).toBe("main.pdf");
  expect(await readFile((await savedPDF.path())!)).toEqual(pdf);
  await page.keyboard.press("Escape");
  await expect(paper).toHaveCount(0);
  await guide.getByRole("link", { name: "Text" }).click();
  const text = page.getByRole("dialog", { name: "local notes.txt" });
  await expect(text.getByText("Ein lokaler Text <ohne HTML>.")).toBeVisible();
  await text.getByRole("button", { name: "Zurück" }).click();

  await guide.getByRole("link", { name: "Archiv" }).click();
  const archive = page.getByRole("dialog", { name: "data.zip" });
  await expect(
    archive.getByText("Für diesen Dateityp gibt es keine Vorschau."),
  ).toBeVisible();
  expect(requests).not.toContain("data.zip");
  const downloaded = page.waitForEvent("download");
  await archive.getByRole("button", { name: "Herunterladen" }).click();
  const download = await downloaded;
  expect(download.suggestedFilename()).toBe("data.zip");
  expect(await readFile((await download.path())!)).toEqual(payload);
  await archive.getByRole("button", { name: "Zurück" }).click();
  await expect(guide.getByRole("heading", { name: "Anleitung" })).toBeVisible();
  expect(requests.filter((value) => value === "docs/guide.md")).toHaveLength(1);
  await guide.getByRole("button", { name: "Schließen" }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
});
