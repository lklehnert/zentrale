type MonacoLocale = "de" | "en";

const environment = globalThis as typeof globalThis & {
  _VSCODE_NLS_MESSAGES?: string[];
  _VSCODE_NLS_LANGUAGE?: string;
};

let germanMessages: string[] | undefined;

// Monaco reads translations while registering its UI. Load its own versioned
// dictionary before the editor, and retain it for later dialog openings.
async function loadMonaco(locale: MonacoLocale) {
  if (locale === "de" && !germanMessages) {
    await import("monaco-editor/nls/lang/de");
    germanMessages = environment._VSCODE_NLS_MESSAGES;
  }

  environment._VSCODE_NLS_MESSAGES =
    locale === "de" ? germanMessages : undefined;
  environment._VSCODE_NLS_LANGUAGE = locale;

  return import("./monaco-runtime");
}

type Options = {
  locale: MonacoLocale;
  dark: boolean;
  name: string;
  text: string;
  language?: string;
  line?: number;
  input?: HTMLTextAreaElement;
};

export async function mountEditor(
  host: HTMLElement,
  options: Options,
  signal: AbortSignal,
) {
  const { monaco, editorLanguage } = await loadMonaco(options.locale);
  if (signal.aborted || !host.isConnected) return;
  const { name, text, line, input } = options;
  let language = options.language;
  if (!input && (text.startsWith("#!") || !language)) {
    const { languageFor } = await import("./syntax-language");
    language = languageFor(name, text) || language;
    signal.throwIfAborted();
  }
  // Read the current draft. The plain editor stays editable during the import.
  const editor = monaco.editor.create(host, {
    value: input?.value ?? text,
    language: editorLanguage(name, text, language),
    theme: options.dark ? "vs-dark" : "vs",
    ariaLabel: name,
    ariaRequired: Boolean(input),
    readOnly: !input,
    domReadOnly: !input,
    automaticLayout: true,
    editContext: false,
    contextmenu: false,
    tabFocusMode: true,
    minimap: { enabled: false },
    fontSize: 14,
    lineHeight: 22,
    lineNumbersMinChars: 3,
    padding: { top: 12, bottom: 12 },
    scrollBeyondLastLine: false,
    wordWrap: "on",
    scrollbar: { alwaysConsumeMouseWheel: false },
    ...(input
      ? { tabSize: 2, insertSpaces: true }
      : { renderLineHighlight: "none" }),
  });
  const model = editor.getModel()!;
  signal.addEventListener(
    "abort",
    () => {
      editor.dispose();
      model.dispose();
    },
    { once: true },
  );
  if (line && line <= model.getLineCount()) {
    editor.createDecorationsCollection([
      {
        range: new monaco.Range(line, 1, line, 1),
        options: { isWholeLine: true, className: "bg-accent-soft" },
      },
    ]);
    editor.setPosition({ lineNumber: line, column: 1 });
    editor.revealLineInCenter(line);
  }
  if (input) {
    editor.onDidChangeModelContent(() => {
      input.value = editor.getValue();
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const field = host.querySelector("textarea");
    if (field && input.getAttribute("aria-invalid") === "true") {
      field.setAttribute("aria-invalid", "true");
      field.setAttribute(
        "aria-describedby",
        input.getAttribute("aria-describedby") ?? "",
      );
    }
    // Let the browser dismiss the dialog with Escape. Monaco owns Escape
    // while its Find control or another editor widget is open.
    host.addEventListener(
      "keydown",
      (event) => {
        if (
          event.key === "Escape" &&
          event.target === field &&
          !host.querySelector(".find-widget.visible")
        )
          event.stopPropagation();
      },
      { capture: true, signal },
    );
    host.hidden = false;
    if (document.activeElement === input) editor.focus();
  }
}

export async function panelEditor(
  host: HTMLElement,
  source: HTMLElement,
  name: string,
  locale: MonacoLocale,
) {
  const dialog = host.closest("dialog");
  if (!dialog?.open) throw new Error("Editor host closed");
  const life = new AbortController();
  // Native close events are queued. The same dialog may already contain
  // a new form when an earlier close arrives.
  dialog.addEventListener(
    "close",
    () => {
      if (!dialog.open || !host.isConnected) life.abort();
    },
    { signal: life.signal },
  );
  const input = source instanceof HTMLTextAreaElement ? source : undefined;
  await mountEditor(
    host,
    {
      name,
      locale,
      input,
      language: input ? "yaml" : undefined,
      line: Number(source.dataset.line) || undefined,
      dark: document.documentElement.classList.contains("dark"),
      text: input ? "" : (source.textContent ?? ""),
    },
    life.signal,
  );
  life.signal.throwIfAborted();
}
