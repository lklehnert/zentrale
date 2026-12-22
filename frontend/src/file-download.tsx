import { Spinner } from "@heroui/react";
import { useEffect, useRef, useState } from "react";
import { Icon } from "./icons";
import { useI18n } from "./preferences";

export function fileError(
  status: number,
  preview: boolean,
  attachment = false,
) {
  if (status === 413)
    return preview
      ? "Die Datei ist zu groß für die Vorschau."
      : "Die Datei ist zu groß für den Download.";
  if (status === 404 && !attachment)
    return "Die Datei wurde im Projekt nicht gefunden.";
  return "Die Datei konnte nicht geladen werden.";
}

function saveFile(href: string, name: string) {
  const link = document.createElement("a");
  link.href = href;
  link.download = name;
  link.click();
}

export function useFileDownload(url: string, name: string, attachment = false) {
  const active = useRef<AbortController | null>(null);
  const [downloading, setDownloading] = useState(false);
  const [downloadError, setDownloadError] = useState("");
  useEffect(() => () => active.current?.abort(), []);

  const download = async () => {
    if (active.current) return;
    // The exported viewer is offline and its CSP forbids fetch, even for data URLs.
    if (url.startsWith("data:")) {
      saveFile(url, name);
      return;
    }
    const request = new AbortController();
    active.current = request;
    setDownloading(true);
    setDownloadError("");
    try {
      const response = await fetch(url, {
        signal: request.signal,
        redirect: "error",
      });
      if (!response.ok) {
        setDownloadError(fileError(response.status, false, attachment));
        return;
      }
      const blob = await response.blob();
      if (request.signal.aborted) return;
      const href = URL.createObjectURL(blob);
      saveFile(href, name);
      setTimeout(() => URL.revokeObjectURL(href), 1000);
    } catch {
      if (!request.signal.aborted) setDownloadError(fileError(0, false));
    } finally {
      active.current = null;
      if (!request.signal.aborted) setDownloading(false);
    }
  };

  return { download, downloading, downloadError };
}

export function FileDownloadButton({
  url,
  name,
  compact,
  attachment,
}: {
  url: string;
  name: string;
  compact?: boolean;
  attachment?: boolean;
}) {
  const { t } = useI18n();
  const label = t("Herunterladen: {name}", { name });
  const { download, downloading, downloadError } = useFileDownload(
    url,
    name,
    attachment,
  );
  return (
    <>
      <button
        type="button"
        title={label}
        aria-label={label}
        disabled={downloading}
        aria-busy={downloading}
        onClick={download}
        className={`grid cursor-pointer place-items-center text-muted transition-colors hover:bg-default hover:text-foreground focus-visible:outline-2 focus-visible:outline-focus disabled:cursor-wait ${compact ? "size-6 rounded-md" : "mr-1.5 size-10 rounded-lg"}`}
      >
        {downloading ? (
          <Spinner size="sm" aria-hidden="true" />
        ) : (
          <Icon
            name="download"
            className={compact ? "size-3.5" : "size-[18px]"}
          />
        )}
      </button>
      {downloadError && (
        <span
          role="alert"
          className="col-span-full px-2 pb-1 text-xs text-danger"
        >
          {t(downloadError)}
        </span>
      )}
    </>
  );
}
