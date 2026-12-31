import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { build, type Plugin } from "vite";

const filename = "assets/transcript-viewer.html";

async function template() {
  const assets = process.env.ZENTRALE_WEB_ASSETS;
  const directory = assets
    ? resolve(assets)
    : mkdtempSync(join(tmpdir(), "zentrale-web-"));
  try {
    if (!assets) {
      execFileSync("sh", ["../crates/web/build.sh", directory], {
        stdio: "inherit",
      });
    }
    const glue = join(directory, "zentrale_web.js");
    const runtime = readFileSync(
      join(directory, "zentrale_web_bg.wasm.gz"),
    ).toString("base64");
    const tikz = readFileSync(
      join(directory, "zentrale_tikz.wasm.gz"),
    ).toString("base64");
    const worker = readFileSync(join(directory, "tikz-worker.js"), "utf8");
    const notices = ["NOTO-SANS", "LUCIDE", "GPUI-KIT", "LOBE-ICONS", "TIKZ"]
      .map((name) =>
        readFileSync(join(directory, `LICENSE-${name}.txt`), "utf8"),
      )
      .join("\n\n");
    if (/<\/script/i.test(notices))
      throw new Error("Cannot embed license text");
    const entry = join(directory, "zentrale-transcript-entry.js");
    const virtualEntry = "\0zentrale-transcript-entry";
    const liveModule = "\0zentrale-live-only";
    const result = await build({
      configFile: false,
      publicDir: false,
      logLevel: "error",
      plugins: [
        {
          name: "zentrale-transcript-entry",
          resolveId(id) {
            if (
              [
                "/terminal.js",
                "/office-runtime.js",
                "/pool-editor.js",
              ].includes(id)
            )
              return liveModule;
            return id === entry ? virtualEntry : undefined;
          },
          load(id) {
            if (id === liveModule)
              return 'throw new Error("This module requires a live workspace");';
            if (id !== virtualEntry) return;
            return `import init, { open_transcript } from ${JSON.stringify(glue)};
function inflate(id) {
  const node = document.getElementById(id);
  const data = node.textContent;
  node.remove();
  const bytes = Uint8Array.fromBase64
    ? Uint8Array.fromBase64(data)
    : Uint8Array.from(atob(data), ch => ch.charCodeAt(0));
  return new Response(new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip")));
}
globalThis.zentraleTikz = async () => ({
  module: await WebAssembly.compile(await inflate("tikz-runtime").arrayBuffer()),
  url: URL.createObjectURL(new Blob([${JSON.stringify(worker)}], {type:"text/javascript"})),
});
async function start() {
  await init({ module_or_path: await inflate("runtime").arrayBuffer() });
  open_transcript(await inflate("transcript-data").text());
}
start().catch(error => {
  console.error(error);
  document.getElementById("startup").textContent = "Der Export konnte nicht geöffnet werden.";
});`;
          },
        },
      ],
      build: {
        write: false,
        target: "es2022",
        lib: { entry, name: "ZentraleTranscript", formats: ["iife"] },
        minify: false,
        rolldownOptions: { output: { codeSplitting: false } },
      },
    });
    const outputs = Array.isArray(result) ? result : [result];
    if (
      outputs.length !== 1 ||
      !("output" in outputs[0]) ||
      outputs[0].output.length !== 1
    ) {
      throw new Error("The transcript must have a single inline script");
    }
    const chunk = outputs[0].output[0];
    if (chunk.type !== "chunk" || /<\/script/i.test(chunk.code)) {
      throw new Error("The transcript script cannot be embedded");
    }
    const digest = createHash("sha256").update(chunk.code).digest("base64");
    return `<!doctype html>
<html lang="de"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-${digest}' 'wasm-unsafe-eval'; style-src 'unsafe-inline'; img-src data: blob:; worker-src blob:; base-uri 'none'; form-action 'none'">
<title>Zentrale (HTML)</title><style>
body{margin:0;height:100dvh;overflow:hidden;background:var(--background,#fff);color:var(--foreground,#212232);font:16px system-ui}
#startup{position:absolute;inset:45% 0 auto;text-align:center}
#accessible-transcript,#response-status{position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%)}
</style></head>
<body><main id="startup">Zentrale …</main><section id="panel" hidden></section>
<ol id="accessible-transcript" hidden></ol><div id="response-status" role="status" aria-atomic="true"></div>
<script id="transcript-data" type="application/gzip">__ZENTRALE_TRANSCRIPT_GZIP__</script>
<script id="tikz-runtime" type="application/gzip">${tikz}</script>
<script id="runtime" type="application/gzip">${runtime}</script>
<script id="licenses" type="text/plain">${notices}</script>
<script>${chunk.code}</script></body></html>\n`;
  } finally {
    if (!assets) rmSync(directory, { recursive: true, force: true });
  }
}

export function transcriptViewer(): Plugin {
  let cached: Promise<string> | undefined;
  const viewer = () => (cached ??= template());
  return {
    name: "zentrale-transcript-viewer",
    async generateBundle() {
      this.emitFile({
        type: "asset",
        fileName: filename,
        source: await viewer(),
      });
    },
    configureServer(server) {
      server.middlewares.use("/" + filename, (_req, response, next) => {
        viewer()
          .then((html) => {
            response.setHeader("Content-Type", "text/html; charset=utf-8");
            response.end(html);
          })
          .catch(next);
      });
    },
  };
}
