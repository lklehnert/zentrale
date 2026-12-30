import { readFileSync } from "node:fs";
import { defineConfig } from "vite";
import { transcriptViewer } from "./scripts/transcript-viewer";

const backend = "http://127.0.0.1:8080";
const socket = { target: backend, ws: true };

export default defineConfig({
  plugins: [
    transcriptViewer(),
    {
      name: "monaco-notices",
      generateBundle() {
        for (const name of ["LICENSE", "ThirdPartyNotices.txt"]) {
          this.emitFile({
            type: "asset",
            fileName: `licenses/monaco/${name}`,
            source: readFileSync(
              new URL(`./node_modules/monaco-editor/${name}`, import.meta.url),
            ),
          });
        }
      },
    },
  ],
  build: {
    // Serve fonts as files, including small Noto Emoji subsets. The app's
    // self-only font policy intentionally does not allow data: URLs.
    assetsInlineLimit: 0,
    rolldownOptions: {
      input: {
        terminal: "src/terminal-renderer.ts",
        "office-runtime": "src/office-runtime.ts",
        "pool-editor": "src/pool-editor.ts",
      },
      preserveEntrySignatures: "exports-only",
      output: {
        entryFileNames: (chunk) =>
          ["terminal", "office-runtime", "pool-editor"].includes(chunk.name)
            ? "[name].js"
            : "assets/[name]-[hash].js",
      },
    },
  },
  server: {
    proxy: {
      "/app/": backend,
      "/oauth/callback": backend,
      "/office-runtime.js": backend,
      "/pool-editor.js": backend,
      "/terminal.js": backend,
      "/api": backend,
      "/transcript-export/": backend,
      "/office/": backend,
      "/attachments/": backend,
      "/agent-ssh/": backend,
      "/events": socket,
      "/pool-test/": socket,
      "/side/": socket,
      "/private-chat": socket,
      "/terminal/": socket,
    },
  },
});
