import { useEffect, useRef, useState, type ReactNode } from "react";
import { FullscreenLoading } from "./fullscreen-dialog";
import { mountEditor } from "./load-monaco";
import { useI18n } from "./preferences";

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
  const { locale, theme, t } = useI18n();
  const host = useRef<HTMLDivElement>(null);
  const [status, setStatus] = useState<"loading" | "ready" | "failed">(
    "loading",
  );

  useEffect(() => {
    if (!host.current) return;
    const life = new AbortController();
    void mountEditor(
      host.current,
      { locale, dark: theme === "dark", name, text, language, line },
      life.signal,
    ).then(
      () => {
        if (!life.signal.aborted) setStatus("ready");
      },
      () => {
        if (!life.signal.aborted) setStatus("failed");
      },
    );
    return () => life.abort();
  }, [locale, theme, name, text, language, line]);
  if (status === "failed") return children;
  return (
    <>
      <div ref={host} className="h-full w-full overflow-hidden" />
      {status === "loading" && (
        <FullscreenLoading label={t("Code-Editor wird geladen …")} />
      )}
    </>
  );
}
