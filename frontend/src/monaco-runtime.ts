import * as monaco from "monaco-editor/editor/editor.api";
import "monaco-editor/languages/definitions/register.all";
import "monaco-editor/editor/contrib/find/browser/findController";
import "monaco-editor/editor/contrib/folding/browser/folding";
import "monaco-editor/editor/contrib/bracketMatching/browser/bracketMatching";
import "monaco-editor/editor/contrib/linesOperations/browser/linesOperations";
import "monaco-editor/editor/contrib/indentation/browser/indentation";
import EditorWorker from "monaco-editor/editor/editor.worker?worker";

// JSON is separate from the lazy language definitions. Load just its tokenizer
// so viewing a file doesn't pull in the JSON language server and its worker.
monaco.languages.register({
  id: "json",
  extensions: [".json", ".jsonc", ".jsonl"],
});
monaco.languages.registerTokensProviderFactory("json", {
  async create() {
    const { createTokenizationSupport } =
      await import("monaco-editor/languages/features/json/tokenization");
    return createTokenizationSupport(true);
  },
});

export function editorLanguage(name: string, text: string, hint?: string) {
  const filename = name.toLowerCase();
  const languages = monaco.languages.getLanguages();
  const id = hint === "bash" ? "shell" : hint;
  const fallback = languages.find((language) => language.id === id);
  // The shared language detector gives a script's interpreter precedence.
  if (text.startsWith("#!") && fallback) return fallback.id;
  const match = languages.find(
    ({ extensions, filenames }) =>
      extensions?.some((extension) =>
        filename.endsWith(extension.toLowerCase()),
      ) || filenames?.some((file) => filename === file.toLowerCase()),
  );
  return match?.id ?? fallback?.id ?? "plaintext";
}

// Vite emits a same-origin worker; editing never needs a CDN or remote service.
globalThis.MonacoEnvironment = {
  getWorker: () => new EditorWorker(),
};

export { monaco };
