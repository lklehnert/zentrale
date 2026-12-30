import * as monaco from "monaco-editor/editor/editor.api";
import "monaco-editor/languages/definitions/yaml/register";
import "monaco-editor/editor/contrib/find/browser/findController";
import "monaco-editor/editor/contrib/folding/browser/folding";
import EditorWorker from "monaco-editor/editor/editor.worker?worker";

globalThis.MonacoEnvironment = {
  getWorker: () => new EditorWorker(),
};

export function mountPoolEditor(
  host: HTMLElement,
  source: HTMLTextAreaElement,
  dark: boolean,
  label: string,
) {
  const editor = monaco.editor.create(host, {
    value: source.value,
    language: "yaml",
    theme: dark ? "vs-dark" : "vs",
    ariaLabel: label,
    automaticLayout: true,
    minimap: { enabled: false },
    scrollBeyondLastLine: false,
    tabSize: 2,
    wordWrap: "on",
  });
  const model = editor.getModel();
  editor.onDidChangeModelContent(() => {
    source.value = editor.getValue();
  });
  const observer = new MutationObserver(() => {
    if (host.isConnected) return;
    observer.disconnect();
    editor.dispose();
    model?.dispose();
  });
  observer.observe(host.parentElement!, { childList: true });
  const focused = document.activeElement === source;
  source.parentElement!.hidden = true;
  host.hidden = false;
  editor.layout();
  if (focused) editor.focus();
}
