import type { ReactNode } from "react";
import { FileIcon } from "./file-icon";
import { FileDownloadButton } from "./file-download";

export function FileLink({
  path,
  attachment,
  href,
  line,
  onOpen,
  onWarm,
  children,
}: {
  path: string;
  attachment?: boolean;
  href: string;
  line?: number;
  onOpen?: () => void;
  onWarm?: () => void;
  children: ReactNode;
}) {
  const name = path.split("/").at(-1) || path;
  return (
    <span className="inline-grid max-w-full grid-cols-[minmax(0,1fr)_auto] items-center rounded-lg border border-separator bg-default/35 align-middle text-[0.94em] leading-5">
      <a
        className="inline-flex min-w-0 items-center gap-1.5 rounded-lg px-1.5 py-0.5 font-medium text-foreground transition-colors hover:bg-default focus-visible:outline-2 focus-visible:outline-focus"
        href={href}
        title={line ? `${path}:${line}` : path}
        download={onOpen ? undefined : name}
        onFocus={onWarm}
        onPointerEnter={onWarm}
        onClick={
          onOpen &&
          ((event) => {
            if (
              event.metaKey ||
              event.ctrlKey ||
              event.shiftKey ||
              event.altKey
            )
              return;
            event.preventDefault();
            onOpen();
          })
        }
      >
        <FileIcon path={path} />
        <span className="min-w-0 [overflow-wrap:anywhere] [&_code]:bg-transparent [&_code]:p-0">
          {children}
        </span>
      </a>
      {!line && (
        <FileDownloadButton
          url={href}
          name={name}
          compact
          attachment={attachment}
        />
      )}
    </span>
  );
}
