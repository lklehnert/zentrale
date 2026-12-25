import {
  useCallback,
  useContext,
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
} from "./fullscreen-dialog";
import { loadRust } from "./rust";
import { useFileDownload } from "./file-download";
import { usePreviewType } from "./file-preview-type";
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
    ({ path, line, url }: WorkspaceFileLocation) => {
      if (openOffice && isOfficeFile(path)) {
        openOffice({
          name: path.split("/").at(-1) ?? path,
          url: `${url}&preview=office`,
          workspace: { path, download: url, nested: stack.length > 0 },
        });
        return;
      }
      const id = next.current++;
      setStack((files) => [...files, { id, path, line, url }]);
    },
    [openOffice, stack.length],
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
      {stack.map(({ id, path, line, url }, index) => (
        <FilePreviewDialog
          key={id}
          path={path}
          line={line}
          url={url}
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
  const { t, theme, locale } = useI18n();
  const name = attachment?.name ?? path.split("/").at(-1) ?? path;
  const format = usePreviewType(name, attachment?.mimeType);
  const { download, downloading, downloadError } = useFileDownload(url, name);
  const host = useRef<HTMLDivElement>(null);
  const [markdown, setMarkdown] = useState<string>();
  const [failed, setFailed] = useState(false);
  const notify = useEffectEvent((text?: string) =>
    text === undefined ? onClose() : setMarkdown(text),
  );
  useLayoutEffect(() => {
    if (!format) return;
    let active = true;
    let view: { free(): void } | undefined;
    void loadRust()
      .then((rust) => {
        if (!active || !host.current) return;
        view = rust.file_preview(
          host.current,
          JSON.stringify({
            name,
            url: attachment?.image ?? url,
            line,
            mime: attachment?.mimeType,
            size: attachment?.size,
          }),
          attachment?.local,
          notify,
        );
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    return () => {
      active = false;
      view?.free();
    };
  }, [format, url, line, name, attachment, theme, locale]);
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
        {failed ? (
          <p role="alert" className="p-4 text-sm text-danger">
            {t("Die Datei konnte nicht geladen werden.")}
          </p>
        ) : !format ? (
          <p className="p-4 text-sm text-muted">
            {t("Für diesen Dateityp gibt es keine Vorschau.")}
          </p>
        ) : (
          <>
            <div ref={host} hidden={markdown !== undefined} />
            {markdown !== undefined && (
              <div className="mx-auto max-w-5xl p-4 sm:p-8">
                <MessageMarkdown
                  content={markdown}
                  documentPath={attachment ? undefined : path}
                  line={line}
                />
              </div>
            )}
          </>
        )}
      </div>
    </FullscreenDialog>
  );
}
