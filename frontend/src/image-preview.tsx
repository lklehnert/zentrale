import { useState } from "react";

import {
  FullscreenDialog,
  FullscreenDialogHeader,
  FullscreenLoading,
} from "./fullscreen-dialog";
import { useI18n } from "./preferences";

export function ImagePreview({
  name,
  src,
  onClose,
}: {
  name: string;
  src: string;
  onClose: () => void;
}) {
  return (
    <FullscreenDialog onClose={onClose}>
      <FullscreenDialogHeader title={name} onClose={onClose} />
      <ImagePreviewContent key={src} name={name} src={src} />
    </FullscreenDialog>
  );
}

export function ImagePreviewContent({
  name,
  src,
}: {
  name: string;
  src: string;
}) {
  const { t } = useI18n();
  const [status, setStatus] = useState<"loading" | "ready" | "error">(
    "loading",
  );
  return (
    <div className="relative flex h-full min-h-0 flex-1 items-center justify-center p-4">
      {status === "error" ? (
        <p role="alert" className="text-sm text-danger">
          {t("Die Datei konnte nicht geladen werden.")}
        </p>
      ) : (
        <img
          src={src}
          alt={name}
          onLoad={() => setStatus("ready")}
          onError={() => setStatus("error")}
          className={`max-h-full max-w-full object-contain ${status === "loading" ? "invisible" : ""}`}
        />
      )}
      {status === "loading" && (
        <FullscreenLoading label={t("Datei wird geladen …")} />
      )}
    </div>
  );
}
