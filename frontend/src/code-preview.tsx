import {
  createContext,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import type { editor } from "monaco-editor/editor/editor.api";

import { FullscreenLoading } from "./fullscreen-dialog";
import type { loadMonaco } from "./load-monaco";
import { useI18n } from "./preferences";

// Only the app supplies the loader. Offline HTML transcripts must stay
// self-contained and cannot load Monaco's worker or language chunks.
export const PreviewEditorLoader = createContext<typeof loadMonaco | null>(
  null,
);

export function CodePreview({
  name,
  text,
  language,
  line,
  children,
}: {
  name: string;
  text: string;
  language?: string;
  line?: number;
  children: ReactNode;
}) {
  const load = useContext(PreviewEditorLoader);
  const { locale, theme, t } = useI18n();
  const host = useRef<HTMLDivElement>(null);
  const [status, setStatus] = useState<"loading" | "ready" | "failed">(
    "loading",
  );

  useEffect(() => {
    if (!load) return;
    let disposed = false;
    let instance: editor.IStandaloneCodeEditor | undefined;
    load(locale)
      .then(({ monaco, editorLanguage }) => {
        if (disposed || !host.current) return;
        instance = monaco.editor.create(host.current, {
          value: text,
          language: editorLanguage(name, text, language),
          theme: theme === "dark" ? "vs-dark" : "vs",
          ariaLabel: name,
          readOnly: true,
          domReadOnly: true,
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
          renderLineHighlight: "none",
          wordWrap: "on",
        });
        if (line && line <= instance.getModel()!.getLineCount()) {
          instance.createDecorationsCollection([
            {
              range: new monaco.Range(line, 1, line, 1),
              options: { isWholeLine: true, className: "bg-accent-soft" },
            },
          ]);
          instance.setPosition({ lineNumber: line, column: 1 });
          instance.revealLineInCenter(line);
        }
        setStatus("ready");
      })
      .catch(() => {
        if (!disposed) setStatus("failed");
      });
    return () => {
      disposed = true;
      const model = instance?.getModel();
      instance?.dispose();
      model?.dispose();
    };
  }, [load, locale, theme, name, text, language, line]);

  if (!load || status === "failed") return children;
  return (
    <>
      <div ref={host} className="h-full w-full overflow-hidden" />
      {status === "loading" && (
        <FullscreenLoading label={t("Code-Editor wird geladen …")} />
      )}
    </>
  );
}
