import {
  useCallback,
  useContext,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import {
  FullscreenDialog,
  FullscreenDialogAction,
  FullscreenDialogHeader,
  FullscreenLoading,
} from "./fullscreen-dialog";
import { ImagePreviewContent } from "./image-preview";
import { MessageMarkdown } from "./message-markdown";
import { isOfficeFile, OpenOfficePreview } from "./office-preview";
import { useI18n } from "./preferences";
import {
  WorkspaceFileContext,
  workspaceFileURL,
  type WorkspaceFileLocation,
} from "./workspace-file-links";

export function WorkspaceFiles({
  projectId,
  agentId,
  directory,
  children,
}: {
  projectId: string;
  agentId: string;
  directory: string;
  children: ReactNode;
}) {
  const [stack, setStack] = useState<
    (WorkspaceFileLocation & { id: number })[]
  >([]);
  const next = useRef(0);
  const office = useContext(OpenOfficePreview);
  const openOffice = office?.open;
  const warm = office?.warm;
  const open = useCallback(
    ({ path, line }: WorkspaceFileLocation) => {
      if (openOffice && isOfficeFile(path)) {
        const url = workspaceFileURL(projectId, agentId, path);
        openOffice({
          name: path.split("/").at(-1) ?? path,
          url: `${url}&preview=office`,
          workspace: { path, download: url, nested: stack.length > 0 },
        });
        return;
      }
      const id = next.current++;
      setStack((files) => [...files, { id, path, line }]);
    },
    [agentId, openOffice, projectId, stack.length],
  );
  const close = (id: number) =>
    setStack((files) => (files.at(-1)?.id === id ? files.slice(0, -1) : files));
  const links = useMemo(
    () => ({ projectId, agentId, directory, open, warm }),
    [projectId, agentId, directory, open, warm],
  );
  return (
    <WorkspaceFileContext.Provider value={links}>
      {children}
      {stack.map(({ id, path, line }, index) => (
        <WorkspaceFileDialog
          key={id}
          path={path}
          line={line}
          url={workspaceFileURL(projectId, agentId, path)}
          nested={index > 0}
          onClose={() => close(id)}
        />
      ))}
    </WorkspaceFileContext.Provider>
  );
}

type Preview = "pdf" | "markdown" | "text" | "image";

function previewType(path: string): Preview | undefined {
  const name = path.split("/").at(-1)?.toLowerCase() ?? "";
  if (/\.(?:png|jpe?g|gif|webp)$/.test(name)) return "image";
  if (name.endsWith(".pdf")) return "pdf";
  if (/\.(?:md|markdown|mdown)$/.test(name)) return "markdown";
  if (
    /\.(?:txt|log|csv|tsv|json|jsonl|ya?ml|toml|ini|xml|tex|rst|py|sh|go|rs|js|tsx?|css|html?|sql)$/.test(
      name,
    ) ||
    /^(?:readme|license|makefile|dockerfile)$/.test(name)
  )
    return "text";
}

function WorkspaceFileDialog({
  path,
  line,
  url,
  nested,
  onClose,
}: {
  path: string;
  line?: number;
  url: string;
  nested: boolean;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const format = previewType(path);
  const name = path.split("/").at(-1) ?? path;
  const [preview, setPreview] = useState<{
    text?: string;
    image?: string;
    error?: string;
  }>({});
  const activeDownload = useRef<AbortController | null>(null);
  const content = useRef<HTMLDivElement>(null);
  const [downloading, setDownloading] = useState(false);
  const [downloadError, setDownloadError] = useState("");
  useEffect(() => () => activeDownload.current?.abort(), []);
  useLayoutEffect(() => {
    if (line !== undefined) {
      content.current?.querySelector("[data-line]")?.scrollIntoView({
        block: "center",
      });
    }
  }, [line, preview.text]);

  const download = async () => {
    if (activeDownload.current) return;
    const request = new AbortController();
    activeDownload.current = request;
    setDownloading(true);
    setDownloadError("");
    try {
      const response = await fetch(url, { signal: request.signal });
      if (!response.ok) {
        setDownloadError(fileError(response.status, false));
        return;
      }
      const blob = await response.blob();
      if (request.signal.aborted) return;
      const href = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = href;
      link.download = name;
      link.click();
      setTimeout(() => URL.revokeObjectURL(href), 1000);
    } catch {
      if (!request.signal.aborted) setDownloadError(fileError(0, false));
    } finally {
      activeDownload.current = null;
      if (!request.signal.aborted) setDownloading(false);
    }
  };

  useEffect(() => {
    if (!format || format === "pdf") return;
    const request = new AbortController();
    let image: string | undefined;
    void (async () => {
      try {
        const response = await fetch(
          `${url}&preview=${format === "image" ? "image" : "text"}`,
          {
            signal: request.signal,
          },
        );
        if (!response.ok) {
          if (!request.signal.aborted)
            setPreview({ error: fileError(response.status, true) });
          return;
        }
        if (format === "image") {
          const blob = await response.blob();
          if (!request.signal.aborted) {
            image = URL.createObjectURL(blob);
            setPreview({ image });
          }
          return;
        }
        const text = await response.text();
        if (!request.signal.aborted) setPreview({ text });
      } catch {
        if (!request.signal.aborted)
          setPreview({ error: "Die Datei konnte nicht geladen werden." });
      }
    })();
    return () => {
      request.abort();
      if (image) URL.revokeObjectURL(image);
    };
  }, [format, url]);

  return (
    <FullscreenDialog onClose={onClose}>
      <FullscreenDialogHeader
        title={name}
        subtitle={line ? `${path}:${line}` : path !== name ? path : undefined}
        nested={nested}
        onClose={onClose}
        actions={
          format !== "pdf" && (
            <FullscreenDialogAction
              icon="download"
              label={t("Herunterladen")}
              isPending={downloading}
              onPress={download}
            />
          )
        }
      />
      {downloadError && (
        <p role="alert" className="shrink-0 px-4 py-2 text-sm text-danger">
          {t(downloadError)}
        </p>
      )}
      <div ref={content} className="relative min-h-0 flex-1 overflow-auto">
        {format === "pdf" ? (
          <PDFViewer name={name} url={url} onClose={onClose} />
        ) : !format ? (
          <p className="p-4 text-sm text-muted">
            {t("Für diesen Dateityp gibt es keine Vorschau.")}
          </p>
        ) : preview.error ? (
          <p role="alert" className="p-4 text-sm text-danger">
            {t(preview.error)}
          </p>
        ) : preview.image ? (
          <ImagePreviewContent name={name} src={preview.image} />
        ) : preview.text !== undefined ? (
          <div className="mx-auto max-w-5xl p-4 sm:p-8">
            {format === "markdown" ? (
              <MessageMarkdown
                content={preview.text}
                documentPath={path}
                line={line}
              />
            ) : (
              <WorkspaceTextPreview text={preview.text} line={line} />
            )}
          </div>
        ) : (
          <FullscreenLoading label={t("Datei wird geladen …")} />
        )}
      </div>
    </FullscreenDialog>
  );
}

function WorkspaceTextPreview({ text, line }: { text: string; line?: number }) {
  const lines = line === undefined ? undefined : text.split(/\r\n|\n|\r/);
  return (
    <pre className="whitespace-pre-wrap break-words font-mono text-sm">
      {lines && line !== undefined && line <= lines.length ? (
        <>
          {line > 1 && `${lines.slice(0, line - 1).join("\n")}\n`}
          <mark
            className="rounded bg-accent-soft text-foreground empty:inline-block empty:h-[1em] empty:w-2"
            data-line={line}
          >
            {lines[line - 1]}
          </mark>
          {line < lines.length && `\n${lines.slice(line).join("\n")}`}
        </>
      ) : (
        text
      )}
    </pre>
  );
}

type PDFViewerWindow = Window & {
  PDFViewerApplication?: {
    initializedPromise: Promise<void>;
    eventBus: {
      on: (event: string, handler: () => void) => void;
      off: (event: string, handler: () => void) => void;
    };
  };
};

function PDFViewer({
  name,
  url,
  onClose,
}: {
  name: string;
  url: string;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const frame = useRef<HTMLIFrameElement>(null);
  const [loading, setLoading] = useState(true);
  const dismiss = useEffectEvent(onClose);
  useLayoutEffect(() => {
    const element = frame.current;
    if (!element) return;
    const listeners = new AbortController();
    const { signal } = listeners;
    const finish = () => setLoading(false);
    const keydown = (event: KeyboardEvent) => {
      // Let PDF.js handle Escape in its own dialogs and toolbars first.
      if (
        event.key === "Escape" &&
        !event.repeat &&
        !element.contentDocument?.querySelector("dialog[open]")
      ) {
        setTimeout(() => {
          if (!signal.aborted && !event.defaultPrevented) dismiss();
        }, 0);
      }
    };
    const listen = () => {
      element.contentWindow?.addEventListener("keydown", keydown, {
        capture: true,
        signal,
      });
    };
    document.addEventListener(
      "webviewerloaded",
      async (event) => {
        const view = (event as CustomEvent<{ source: PDFViewerWindow }>).detail
          .source;
        if (view !== element.contentWindow) return;
        listen();
        const app = view.PDFViewerApplication;
        if (!app) return;
        // A password prompt also needs to be visible before the first page.
        view.document.getElementById("passwordDialog")?.addEventListener(
          "toggle",
          () => {
            if (view.document.querySelector("#passwordDialog[open]")) finish();
          },
          { signal },
        );
        await app.initializedPromise;
        if (signal.aborted) return;
        app.eventBus.on("pagerendered", finish);
        app.eventBus.on("documenterror", finish);
        signal.addEventListener(
          "abort",
          () => {
            app.eventBus.off("pagerendered", finish);
            app.eventBus.off("documenterror", finish);
          },
          { once: true },
        );
      },
      { signal },
    );
    element.addEventListener(
      "load",
      () => {
        listen();
        if (
          !(element.contentWindow as PDFViewerWindow | null)
            ?.PDFViewerApplication
        )
          finish();
      },
      { signal },
    );
    return () => listeners.abort();
  }, []);
  return (
    <>
      <iframe
        ref={frame}
        title={name}
        src={`/pdfjs/web/viewer.html?${new URLSearchParams({ file: url })}`}
        className="block h-full w-full border-0"
        inert={loading}
      />
      {loading && <FullscreenLoading label={t("Datei wird geladen …")} />}
    </>
  );
}

function fileError(status: number, preview: boolean) {
  if (status === 413)
    return preview
      ? "Die Datei ist zu groß für die Vorschau."
      : "Die Datei ist zu groß für den Download.";
  if (status === 404) return "Die Datei wurde im Projekt nicht gefunden.";
  return "Die Datei konnte nicht geladen werden.";
}
