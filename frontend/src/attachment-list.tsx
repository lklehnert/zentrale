import { Spinner } from "@heroui/react";
import {
  createContext,
  useContext,
  useEffect,
  useState,
  type ReactNode,
} from "react";
import {
  attachmentPath,
  type Attachment,
  type AttachmentReference,
} from "./attachments";
import type { DraftAttachment } from "./composer-attachments";
import { FileDownloadButton } from "./file-download";
import { FileIcon } from "./file-icon";
import { FileLink } from "./file-link";
import { previewType, type PreviewType } from "./file-preview-type";
import { Icon } from "./icons";
import { isOfficeFile, OpenOfficePreview } from "./office-preview";
import { useI18n } from "./preferences";

export const ArchivedAttachments = createContext<Record<
  string,
  Record<string, string | null>
> | null>(null);

export const AttachmentLinks = createContext<ReadonlyMap<
  string,
  AttachmentReference
> | null>(null);

export type AttachmentPreview = {
  name: string;
  size: number;
  format: PreviewType;
  mimeType: string;
  url: string;
  image?: string;
  local?: File;
};
export const OpenAttachmentPreview = createContext<
  ((file: AttachmentPreview) => void) | null
>(null);

type Item = Attachment | DraftAttachment;

function itemFile(item: Item) {
  return "mimeType" in item ? item : (item.file ?? item.uploaded);
}

function useAttachment(agentId: string, item: Item) {
  const archive = useContext(ArchivedAttachments);
  const office = useContext(OpenOfficePreview);
  const preview = useContext(OpenAttachmentPreview);
  const draft = "mimeType" in item ? undefined : item;
  const local = draft?.file;
  const file = itemFile(item);
  const { name, size } = file;
  const mimeType = "mimeType" in file ? file.mimeType : file.type;
  const format = previewType(name, mimeType);
  const path = attachmentPath(agentId, item.id);
  let url: string | undefined;
  let image: string | undefined;
  if (archive === null) {
    url = draft?.localURL ?? `${path}?download=1`;
    if (format === "image") image = draft?.localURL ?? path;
  } else {
    const data = archive[agentId]?.[item.id];
    if (typeof data === "string") {
      url = `data:application/octet-stream;base64,${data}`;
      if (format === "image") image = `data:${mimeType};base64,${data}`;
    }
  }
  const editor = archive === null && isOfficeFile(name) ? office : null;
  let open: (() => void) | undefined;
  if (url && editor) open = () => editor.open({ name, url, local });
  else if (url && preview && format && (!archive || image)) {
    open = () => preview({ name, size, format, mimeType, url, image, local });
  }
  const warm = editor ? () => editor.warm(name) : undefined;
  return {
    name,
    size,
    image,
    url,
    open,
    warm,
    path: "path" in file ? file.path : "",
  };
}

export function AttachmentLink({
  agentId,
  attachment,
  children,
}: AttachmentReference & { children: ReactNode }) {
  const { t } = useI18n();
  const { name, url, open, warm } = useAttachment(agentId, attachment);
  if (!url)
    return (
      <span className="text-muted">
        {children} ({t("Nicht im Export enthalten")})
      </span>
    );
  return (
    <FileLink attachment path={name} href={url} onOpen={open} onWarm={warm}>
      {children}
    </FileLink>
  );
}

function fileSize(bytes: number, locale: string) {
  const unit = bytes >= 1024 ** 2 ? 2 : bytes >= 1024 ? 1 : 0;
  const value = (bytes / 1024 ** unit).toLocaleString(locale, {
    maximumFractionDigits: 1,
  });
  return `${value} ${["B", "KiB", "MiB"][unit]}`;
}

function Thumbnail({ name, src }: { name: string; src?: string }) {
  const [failed, setFailed] = useState<string>();
  if (!src || failed === src) return <FileIcon path={name} tile />;
  return (
    <img
      src={src}
      alt={name}
      loading="lazy"
      decoding="async"
      onError={() => setFailed(src)}
      className="size-11 shrink-0 rounded-lg bg-default object-cover"
    />
  );
}

type DraftActions = {
  onRemove: (id: string) => void;
  disabled: boolean;
  progress?: number;
};

const actionStyle =
  "mr-1 grid size-10 shrink-0 cursor-pointer place-items-center rounded-lg text-muted transition-colors hover:bg-default focus-visible:outline-2 focus-visible:outline-focus";

function AttachmentCard({
  agentId,
  item,
  draft,
  index,
}: {
  agentId: string;
  item: Item;
  draft?: DraftActions;
  index: number;
}) {
  const file = useAttachment(agentId, item);
  return (
    <FileCard
      {...file}
      id={item.id}
      draft={draft}
      index={index}
      missing={!file.url}
    />
  );
}

// This component knows nothing about agent IDs, storage or previews.
// Private files supply an explicit in-memory download action and no URL.
export function FileCard({
  id,
  name,
  size,
  image,
  url,
  open,
  warm,
  path,
  draft,
  index = 0,
  missing,
  save,
}: {
  id: string;
  name: string;
  size: number;
  image?: string;
  url?: string;
  open?: () => void;
  warm?: () => void;
  path?: string;
  draft?: DraftActions;
  index?: number;
  missing?: boolean;
  save?: () => void;
}) {
  const { t, numberLocale } = useI18n();
  const extension = /\.([a-z0-9]{1,8})$/i.exec(name)?.[1].toUpperCase();
  const download = t("Herunterladen: {name}", { name });
  const remove = t("Anhang entfernen: {name}", { name });
  const body = (
    <>
      <Thumbnail name={name} src={image} />
      <span className="min-w-0 flex-1 text-left">
        <span className="block truncate text-sm font-medium">{name}</span>
        <span className="block truncate text-xs leading-5 text-muted">
          {missing ? (
            t("Nicht im Export enthalten")
          ) : (
            <>
              {extension && `${extension} · `}
              {fileSize(size, numberLocale)}
            </>
          )}
        </span>
      </span>
    </>
  );
  const bodyStyle = "flex min-w-0 flex-1 items-center gap-2.5 rounded-xl p-2";
  const interactive = `${bodyStyle} cursor-pointer transition-colors hover:bg-default/60 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-focus`;
  return (
    <li
      className={`grid w-full min-w-0 max-w-full grid-cols-[minmax(0,1fr)_auto] items-center rounded-xl border border-separator bg-surface sm:w-72 ${draft ? "max-sm:shrink-0 max-sm:snap-start max-sm:not-only:max-w-[85%]" : ""}`}
    >
      {open ? (
        <button
          type="button"
          className={interactive}
          aria-label={image ? t("Bild öffnen: {name}", { name }) : name}
          title={t("Vorschau: {name}", { name }) + (path ? `\n${path}` : "")}
          onClick={open}
          disabled={draft?.disabled}
          onFocus={warm}
          onPointerEnter={warm}
        >
          {body}
        </button>
      ) : url && !draft ? (
        <a
          className={interactive}
          href={url}
          download={name}
          aria-label={download}
          title={download + (path ? `\n${path}` : "")}
        >
          {body}
        </a>
      ) : (
        <span className={bodyStyle} title={name}>
          {body}
        </span>
      )}
      {draft?.progress !== undefined && index <= draft.progress ? (
        <span
          className="mr-1 grid size-10 shrink-0 place-items-center text-success-soft-foreground"
          aria-hidden="true"
        >
          {index === draft.progress ? (
            <Spinner size="sm" />
          ) : (
            <Icon name="check" />
          )}
        </span>
      ) : draft ? (
        <button
          type="button"
          className={`${actionStyle} hover:text-danger disabled:cursor-default disabled:opacity-40`}
          aria-label={remove}
          title={remove}
          disabled={draft.disabled}
          onClick={() => draft.onRemove(id)}
        >
          <Icon name="close" className="size-4" />
        </button>
      ) : save ? (
        <button
          type="button"
          className={actionStyle}
          title={download}
          aria-label={download}
          onClick={save}
        >
          <Icon name="download" className="size-4" />
        </button>
      ) : url ? (
        <FileDownloadButton url={url} name={name} attachment />
      ) : null}
    </li>
  );
}

export function AttachmentList({
  attachments,
  agentId,
  draft,
}: {
  attachments: Item[];
  agentId: string;
  draft?: DraftActions;
}) {
  const { t, numberLocale } = useI18n();
  const warm = useContext(OpenOfficePreview)?.warm;
  const archived = useContext(ArchivedAttachments) !== null;
  const officeName =
    draft || archived
      ? undefined
      : attachments.map(itemFile).find((file) => isOfficeFile(file.name))?.name;
  useEffect(() => {
    if (officeName) warm?.(officeName);
  }, [officeName, warm]);
  if (!attachments.length) return null;
  return (
    <>
      {draft && attachments.length > 1 && (
        <p className="mb-1.5 text-xs font-medium text-muted">
          {attachments.length} {t("Anhänge")} ·{" "}
          {fileSize(
            attachments.reduce((total, item) => total + itemFile(item).size, 0),
            numberLocale,
          )}
        </p>
      )}
      <ul
        aria-label={t("Anhänge")}
        className={`flex min-w-0 gap-2 ${draft ? "mb-2 snap-x overflow-x-auto overscroll-contain sm:max-h-[min(30dvh,9rem)] sm:flex-wrap sm:overflow-y-auto" : "mt-3 flex-wrap first:mt-0"}`}
      >
        {attachments.map((item, index) => (
          <AttachmentCard
            key={item.id}
            item={item}
            index={index}
            agentId={agentId}
            draft={draft}
          />
        ))}
      </ul>
    </>
  );
}
