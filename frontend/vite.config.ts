import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
import { transcriptViewer } from "./scripts/transcript-viewer";

const backend = "http://127.0.0.1:8080";
const socket = { target: backend, ws: true };

export default defineConfig({
  plugins: [react(), tailwindcss(), transcriptViewer()],
  build: {
    // Serve fonts as files, including small Noto Emoji subsets. The app's
    // self-only font policy intentionally does not allow data: URLs.
    assetsInlineLimit: 0,
    rolldownOptions: {
      input: {
        index: "index.html",
        terminal: "src/terminal-screen.ts",
        "code-editor": "src/load-monaco.ts",
        "diff-syntax": "src/diff-syntax.ts",
        "office-runtime": "src/office-runtime.ts",
      },
      preserveEntrySignatures: "exports-only",
      output: {
        entryFileNames: (chunk) =>
          ["terminal", "office-runtime", "diff-syntax", "code-editor"].includes(
            chunk.name,
          )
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
      "/terminal.js": backend,
      "/diff-syntax.js": backend,
      "/code-editor.js": backend,
      "/graphql": backend,
      "/transcript-export/": backend,
      "/office/": backend,
      "/attachments/": backend,
      "/short-chat-knowledge": backend,
      "/agent-ssh/": backend,
      "/workspace-file/": backend,
      "/workspace-changes/": backend,
      "/events": socket,
      "/side/": socket,
      "/private-chat": socket,
      "/terminal/": socket,
      "/ide/": socket,
      "/preview/": socket,
    },
  },
});
