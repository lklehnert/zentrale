import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import type { Plugin } from "vite";

const filename = "assets/transcript-viewer.html";

export function transcriptViewer(): Plugin {
  function template() {
    return process.env.ZENTRALE_VIEWER
      ? readFileSync(process.env.ZENTRALE_VIEWER)
      : execFileSync("sh", ["../crates/transcript/build.sh"], {
          maxBuffer: 8 * 1024 * 1024,
        });
  }
  return {
    name: "zentrale-transcript-viewer",
    generateBundle() {
      this.emitFile({ type: "asset", fileName: filename, source: template() });
    },
    configureServer(server) {
      server.middlewares.use("/" + filename, (_req, response) => {
        response.setHeader("Content-Type", "text/html; charset=utf-8");
        response.end(template());
      });
    },
  };
}
