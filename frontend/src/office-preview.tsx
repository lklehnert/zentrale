import {
  createContext,
  useCallback,
  useEffect,
  useEffectEvent,
  useId,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { createPortal } from "react-dom";

import { loadRust } from "./rust";
import {
  FullscreenDialogHeader,
  FullscreenDownload,
  FullscreenLoading,
  fullscreenDialogClass,
} from "./fullscreen-dialog";
import { useI18n } from "./preferences";

const editors: Record<string, string> = {
  xls: "spreadsheeteditor",
  xlsx: "spreadsheeteditor",
  doc: "documenteditor",
  docx: "documenteditor",
  ppt: "presentationeditor",
  pptx: "presentationeditor",
};

function extensionOf(name: string) {
  return /\.([a-z0-9]+)$/i.exec(name)?.[1].toLowerCase() ?? "";
}

export function isOfficeFile(name: string) {
  return Object.hasOwn(editors, extensionOf(name));
}

type OfficeFile = {
  name: string;
  url: string;
  local?: File;
  workspace?: { path: string; download: string; nested: boolean };
};

type OfficeSlot = {
  id: number;
  editor: string;
  file?: OfficeFile & { scope: string };
  used: number;
  failed?: boolean;
};

function OfficeDocument({
  editor,
  file,
  onReady,
  onError,
  onDismiss,
}: {
  editor: string;
  file?: OfficeFile;
  onDismiss: () => void;
  onReady: () => void;
  onError: () => void;
}) {
  const { t, locale } = useI18n();
  const frame = useRef<HTMLIFrameElement>(null);
  type Viewer = {
    open(name: string, source: File | string): void;
    free(): void;
  };
  const runtime = useRef<Promise<Viewer | undefined>>(null);
  const [status, setStatus] = useState<
    "starting" | "loading" | "ready" | "error"
  >("starting");
  const source = file?.local ?? file?.url;
  const name = file?.name;
  const update = useEffectEvent((next: typeof status | "dismiss") => {
    if (next === "dismiss") {
      onDismiss();
      return;
    }
    setStatus(next);
    if (next === "ready") onReady();
    if (next === "error") onError();
  });
  useEffect(() => {
    const child = frame.current;
    if (!child) return;
    let disposed = false;
    const viewer = loadRust()
      .then(({ OfficeViewer }) => {
        if (!disposed)
          return new OfficeViewer(child, editor, locale, update) as Viewer;
      })
      .catch(() => {
        if (!disposed) update("error");
        return undefined;
      });
    runtime.current = viewer;
    return () => {
      disposed = true;
      void viewer.then((v) => v?.free());
    };
  }, [editor, locale]);

  useEffect(() => {
    if (!source || !name) return;
    let disposed = false;
    void runtime.current?.then((viewer) => {
      if (!disposed) viewer?.open(name, source);
    });
    return () => {
      disposed = true;
    };
  }, [name, source, locale]);

  return (
    <div className="relative h-full min-h-0">
      <iframe
        ref={frame}
        title={name ? `Euro-Office · ${name}` : "Euro-Office"}
        sandbox="allow-scripts"
        referrerPolicy="no-referrer"
        className={`absolute inset-0 size-full border-0 ${status === "ready" ? "" : "invisible"}`}
      />
      {file && (status === "loading" || status === "starting") && (
        <FullscreenLoading
          label={t(
            status === "starting"
              ? "Office-Vorschau wird gestartet …"
              : "Datei wird geladen …",
          )}
        />
      )}
      {file && status === "error" && (
        <p className="p-4 text-sm text-danger" role="alert">
          {t(
            "Die Office-Vorschau konnte nicht geöffnet werden. Du kannst die Datei herunterladen.",
          )}
        </p>
      )}
    </div>
  );
}

export const OpenOfficePreview = createContext<{
  open: (file: OfficeFile) => void;
  warm: (name: string) => void;
} | null>(null);

export function OfficePreviews({
  scope,
  children,
}: {
  scope: string;
  children: ReactNode;
}) {
  const [{ slots, selected }, setSessions] = useState<{
    slots: OfficeSlot[];
    selected?: number;
  }>({ slots: [] });
  const clock = useRef(0);
  const { locale } = useI18n();

  const warmEditor = useCallback((editor: string) => {
    const id = ++clock.current;
    setSessions((current) => {
      if (current.slots.some((slot) => !slot.file)) return current;
      return {
        ...current,
        slots: [...current.slots, { id, editor, used: id }],
      };
    });
  }, []);
  const warm = useCallback(
    (name: string) => {
      const editor = editors[extensionOf(name)];
      if (editor) warmEditor(editor);
    },
    [warmEditor],
  );

  const open = useCallback(
    (file: OfficeFile) => {
      const editor = editors[extensionOf(file.name)];
      if (!editor) return;
      const used = ++clock.current;
      setSessions(({ slots }) => {
        const existing =
          !file.workspace &&
          slots.find(
            (slot) =>
              !slot.failed &&
              slot.file?.url === file.url &&
              slot.file.scope === scope,
          );
        if (existing) {
          return {
            slots: slots.map((slot) =>
              slot.id === existing.id ? { ...slot, used } : slot,
            ),
            selected: existing.id,
          };
        }

        const spare = slots.find(
          (slot) => !slot.file && slot.editor === editor,
        );
        const next = {
          id: spare?.id ?? used,
          editor,
          used,
          file: { ...file, scope },
        };
        const previous = slots
          .filter(
            (slot) =>
              slot.file?.scope === scope &&
              slot.file.url !== file.url &&
              !slot.failed &&
              !slot.file.workspace &&
              !slot.file.local,
          )
          .sort((a, b) => b.used - a.used)[0];
        // Keep the previous attachment. Preserve DOM order so moving an
        // iframe never causes the browser to destroy its browsing context.
        const nextSlots = slots.flatMap((slot) =>
          slot === spare ? [next] : slot === previous ? [slot] : [],
        );
        if (!spare) nextSlots.push(next);
        return { slots: nextSlots, selected: next.id };
      });
    },
    [scope],
  );

  useEffect(() => {
    setSessions(({ slots }) => ({
      slots: slots.filter((slot) => !slot.file || slot.file.scope === scope),
    }));
  }, [scope]);

  const close = useCallback(() => {
    setSessions(({ slots }) => ({
      slots: slots.filter((slot) => !slot.file?.workspace && !slot.file?.local),
    }));
  }, []);
  const fail = useCallback((id: number) => {
    setSessions((current) => ({
      ...current,
      slots: current.slots.flatMap((slot) =>
        slot.id !== id ? [slot] : slot.file ? [{ ...slot, failed: true }] : [],
      ),
    }));
  }, []);
  const controls = useMemo(() => ({ open, warm }), [open, warm]);
  return (
    <OpenOfficePreview.Provider value={controls}>
      {children}
      {createPortal(
        slots.map(({ id, editor, file }) => (
          <OfficePreview
            key={`${locale}/${id}`}
            editor={editor}
            file={file}
            open={id === selected && file?.scope === scope}
            onClose={close}
            onReady={() => warmEditor(editor)}
            onError={() => fail(id)}
          />
        )),
        document.body,
      )}
    </OpenOfficePreview.Provider>
  );
}

function OfficePreview({
  editor,
  file,
  open,
  onClose,
  onReady,
  onError,
}: {
  editor: string;
  file?: OfficeFile;
  open: boolean;
  onClose: () => void;
  onReady: () => void;
  onError: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useId();
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (open && !element.open) element.showModal();
    if (!open && element.open) element.close();
  }, [open]);
  const dismiss = () => {
    dialog.current?.close();
    onClose();
  };
  // Firefox needs a laid-out frame to resolve the warm editor's theme colors.
  return (
    <dialog
      ref={dialog}
      data-react-aria-top-layer
      aria-labelledby={heading}
      inert={!open}
      className={`${fullscreenDialogClass} fixed inset-0 m-0 w-full max-w-none [&:not([open])]:invisible`}
      onCancel={(event) => {
        event.preventDefault();
        dismiss();
      }}
      onKeyDown={(event) => {
        if (event.key !== "Escape" || event.defaultPrevented) return;
        event.preventDefault();
        event.stopPropagation();
        dismiss();
      }}
    >
      <FullscreenDialogHeader
        title={file?.name}
        titleId={heading}
        subtitle={
          file?.workspace?.path !== file?.name
            ? file?.workspace?.path
            : undefined
        }
        nested={file?.workspace?.nested}
        onClose={dismiss}
        actions={
          file && (
            <FullscreenDownload
              href={file.workspace?.download ?? file.url}
              name={file.name}
            />
          )
        }
      />
      <div className="min-h-0 flex-1">
        <OfficeDocument
          editor={editor}
          file={file}
          onDismiss={() => {
            if (open) dismiss();
          }}
          onReady={onReady}
          onError={onError}
        />
      </div>
    </dialog>
  );
}
