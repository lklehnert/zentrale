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
  FullscreenDownload,
  FullscreenLoading,
} from "./fullscreen-dialog";
import { loadRust } from "./rust";
import { fileError, useFileDownload } from "./file-download";
import { ImagePreviewContent } from "./image-preview";
import { CodePreview } from "./code-preview";
import { hasGaebRoot, previewType, sourceLanguage } from "./file-preview-type";
import {
  AttachmentLinks,
  OpenAttachmentPreview,
  type AttachmentPreview,
} from "./attachment-list";
import { attachmentReferences } from "./attachments";
import type { Message } from "./generated";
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
        <FilePreviewDialog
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

export function ConversationFiles({
  messages,
  children,
}: {
  messages?: Message[];
  children: ReactNode;
}) {
  const links = useMemo(() => attachmentReferences(messages ?? []), [messages]);
  const [file, setFile] = useState<AttachmentPreview>();
  return (
    <OpenAttachmentPreview.Provider value={setFile}>
      <AttachmentLinks.Provider value={links}>
        {children}
      </AttachmentLinks.Provider>
      {file && (
        // Uploaded Markdown has no directory in the project's file system.
        <WorkspaceFileContext.Provider value={null}>
          <FilePreviewDialog
            path={file.name}
            url={file.url}
            attachment={file}
            nested={false}
            onClose={() => setFile(undefined)}
          />
        </WorkspaceFileContext.Provider>
      )}
    </OpenAttachmentPreview.Provider>
  );
}

function GaebPreview({ name, bytes }: { name: string; bytes: Uint8Array }) {
  const { t, numberLocale } = useI18n();
  const translate = useEffectEvent((label: string) => t(label));
  const host = useRef<HTMLDivElement>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let cancelled = false;
    let viewer: { free(): void } | undefined;
    loadRust()
      .then(({ GaebViewer }) => {
        if (!cancelled && host.current)
          viewer = new GaebViewer(
            host.current,
            name,
            bytes,
            numberLocale === "de-DE",
            translate,
          );
      })
      .catch(() => {
        if (!cancelled) setFailed(true);
      });
    return () => {
      cancelled = true;
      viewer?.free();
    };
  }, [name, bytes, numberLocale]);
  return failed ? (
    <p role="alert" className="p-4 text-sm text-danger">
      {t("Diese GAEB-Datei ist ungültig oder wird nicht unterstützt.")}
    </p>
  ) : (
    <div ref={host} />
  );
}

function FilePreviewDialog({
  path,
  line,
  url,
  attachment,
  nested,
  onClose,
}: {
  path: string;
  line?: number;
  url: string;
  attachment?: AttachmentPreview;
  nested: boolean;
  onClose: () => void;
}) {
  const { t, theme } = useI18n();
  const format = attachment?.format ?? previewType(path);
  const name = attachment?.name ?? path.split("/").at(-1) ?? path;
  const [preview, setPreview] = useState<{
    gaeb?: Uint8Array;
    text?: string;
    image?: string;
    error?: string;
  }>({});
  const { download, downloading, downloadError } = useFileDownload(url, name);

  useEffect(() => {
    if (!format || format === "pdf" || attachment?.image) return;
    const request = new AbortController();
    let image: string | undefined;
    const limit = format === "gaeb" ? 20 * 1024 * 1024 : 2 * 1024 * 1024;
    async function readDocument(file: Blob) {
      if (request.signal.aborted) return;
      if (file.size > limit) {
        setPreview({ error: fileError(413, true) });
        return;
      }
      if (format !== "gaeb") {
        const text = await file.text();
        if (request.signal.aborted) return;
        // Some exporters use a generic XML extension. Only opt in if the
        // document root is GAEB, keeping ordinary XML in the source viewer.
        if (!/\.xml$/i.test(name) || !hasGaebRoot(text)) {
          setPreview({ text });
          return;
        }
      }
      const bytes = await file.arrayBuffer();
      if (!request.signal.aborted) setPreview({ gaeb: new Uint8Array(bytes) });
    }
    void (async () => {
      try {
        if (attachment && attachment.size > limit) {
          setPreview({ error: fileError(413, true) });
          return;
        }
        if (attachment?.local) {
          await readDocument(attachment.local);
          return;
        }
        const response = await fetch(
          attachment
            ? url
            : `${url}&preview=${format === "image" || format === "gaeb" ? format : "text"}`,
          {
            signal: request.signal,
            redirect: "error",
          },
        );
        if (!response.ok) {
          if (!request.signal.aborted)
            setPreview({
              error: fileError(response.status, true, !!attachment),
            });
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
        await readDocument(await response.blob());
      } catch {
        if (!request.signal.aborted)
          setPreview({ error: "Die Datei konnte nicht geladen werden." });
      }
    })();
    return () => {
      request.abort();
      if (image) URL.revokeObjectURL(image);
    };
  }, [format, url, attachment, name]);

  const image = attachment?.image ?? preview.image;
  const language =
    preview.text && format !== "markdown"
      ? sourceLanguage(name, preview.text, attachment?.mimeType)
      : undefined;
  return (
    <FullscreenDialog
      onClose={onClose}
      className={theme === "light" ? "[--background:var(--surface)]" : ""}
    >
      <FullscreenDialogHeader
        title={name}
        subtitle={line ? `${path}:${line}` : path !== name ? path : undefined}
        nested={nested}
        onClose={onClose}
        actions={
          format !== "pdf" &&
          (attachment ? (
            <FullscreenDownload href={url} name={name} />
          ) : (
            <FullscreenDialogAction
              icon="download"
              label={t("Herunterladen")}
              isPending={downloading}
              onPress={download}
            />
          ))
        }
      />
      {downloadError && (
        <p role="alert" className="shrink-0 px-4 py-2 text-sm text-danger">
          {t(downloadError)}
        </p>
      )}
      <div className="relative min-h-0 flex-1 overflow-auto">
        {format === "pdf" ? (
          <PDFViewer
            name={name}
            url={attachment?.local ? `${url}#${encodeURIComponent(name)}` : url}
            onClose={onClose}
          />
        ) : !format ? (
          <p className="p-4 text-sm text-muted">
            {t("Für diesen Dateityp gibt es keine Vorschau.")}
          </p>
        ) : preview.error ? (
          <p role="alert" className="p-4 text-sm text-danger">
            {t(preview.error)}
          </p>
        ) : image ? (
          <ImagePreviewContent name={name} src={image} />
        ) : preview.gaeb ? (
          <GaebPreview name={name} bytes={preview.gaeb} />
        ) : preview.text === "" ? (
          <p className="p-4 text-sm text-muted">{t("Leere Datei.")}</p>
        ) : preview.text !== undefined ? (
          format === "code" || language ? (
            <CodePreview
              name={name}
              text={preview.text}
              language={language}
              line={line}
            >
              <DocumentPreview text={preview.text} line={line} />
            </CodePreview>
          ) : (
            <DocumentPreview
              text={preview.text}
              line={line}
              markdown={format === "markdown"}
              documentPath={attachment ? undefined : path}
            />
          )
        ) : (
          <FullscreenLoading label={t("Datei wird geladen …")} />
        )}
      </div>
    </FullscreenDialog>
  );
}

function DocumentPreview({
  text,
  line,
  markdown,
  documentPath,
}: {
  text: string;
  line?: number;
  markdown?: boolean;
  documentPath?: string;
}) {
  const content = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (line !== undefined) {
      content.current?.querySelector("[data-line]")?.scrollIntoView({
        block: "center",
      });
    }
  }, [line, text]);
  return (
    <div ref={content} className="mx-auto max-w-5xl p-4 sm:p-8">
      {markdown ? (
        <MessageMarkdown
          content={text}
          documentPath={documentPath}
          line={line}
        />
      ) : (
        <WorkspaceTextPreview text={text} line={line} />
      )}
    </div>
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
