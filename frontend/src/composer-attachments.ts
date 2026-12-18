import {
  useEffect,
  useRef,
  useState,
  type ClipboardEvent,
  type DragEvent,
} from "react";
import {
  MAX_ATTACHMENTS,
  MAX_ATTACHMENT_BYTES,
  MAX_ATTACHMENT_TOTAL,
  attachmentPath,
  isPreviewImage,
  largeTextPaste,
  type Attachment,
} from "./attachments";
import { useAPI } from "./api";
import {
  readDraftFiles,
  saveDraftFiles,
  savedDraftFileId,
  type DraftFile,
} from "./draft-attachments";
import { newResourceId } from "./resource-id";

const attachmentCountError = `Höchstens ${MAX_ATTACHMENTS} Anhänge pro Nachricht.`;

type DraftAttachment = DraftFile & { preview: string };

function withPreview(agentId: string, item: DraftFile): DraftAttachment {
  const mimeType = item.file ? item.file.type : item.uploaded.mimeType;
  const preview = !isPreviewImage(mimeType)
    ? ""
    : item.file
      ? URL.createObjectURL(item.file)
      : attachmentPath(agentId, item.id);
  return { ...item, preview };
}

function releasePreview(item: DraftAttachment) {
  if (item.preview.startsWith("blob:")) URL.revokeObjectURL(item.preview);
}

export function useComposerAttachments(
  agentId: string,
  storageKey: string | null,
) {
  const api = useAPI();
  const [items, setItems] = useState<DraftAttachment[]>([]);
  const itemsRef = useRef(items);
  const [restoring, setRestoring] = useState(() =>
    Boolean(storageKey && savedDraftFileId(storageKey)),
  );
  const [storageError, setStorageError] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [uploading, setUploading] = useState(false);
  const [progress, setProgress] = useState(0);
  const [dragging, setDragging] = useState(false);
  const dragDepth = useRef(0);
  const controller = useRef<AbortController | null>(null);
  const alive = useRef(true);
  const saveVersion = useRef(0);
  const pendingSave = useRef(Promise.resolve());

  const persist = (key: string, current: DraftAttachment[]) => {
    const version = ++saveVersion.current;
    // Files selected locally can be uploaded again with the same IDs after a
    // reload, even when a new short chat has a different destination ID.
    const saved = current.map(({ id, file, uploaded }): DraftFile =>
      file ? { id, file } : { id, uploaded },
    );
    setSaving(true);
    pendingSave.current = saveDraftFiles(key, saved).then(
      () => {
        if (alive.current && version === saveVersion.current) {
          setStorageError("");
          setSaving(false);
        }
      },
      () => {
        if (alive.current && version === saveVersion.current) {
          setStorageError(
            "Anhänge konnten im Browser nicht gespeichert werden.",
          );
          setSaving(false);
        }
      },
    );
  };

  const replaceItems = (next: DraftAttachment[]) => {
    itemsRef.current = next;
    setItems(next);
    if (storageKey && !restoring) persist(storageKey, next);
  };

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      controller.current?.abort();
      itemsRef.current.forEach(releasePreview);
    };
  }, []);
  useEffect(() => {
    const savedId = storageKey && savedDraftFileId(storageKey);
    if (!savedId) return;

    let active = true;
    void readDraftFiles(savedId).then(
      (saved) => {
        if (!active) return;
        // A message edited from the queue can contribute files while the
        // browser is loading the saved draft.
        const added = itemsRef.current;
        const ids = new Set(added.map((item) => item.id));
        const merged = [
          ...saved
            .filter((item) => !ids.has(item.id))
            .map((item) => withPreview(agentId, item)),
          ...added,
        ];
        itemsRef.current = merged;
        setItems(merged);
        setRestoring(false);
        if (added.length && storageKey) persist(storageKey, merged);
      },
      () => {
        if (!active) return;
        setStorageError("Gespeicherte Anhänge konnten nicht geladen werden.");
        setRestoring(false);
      },
    );
    return () => {
      active = false;
    };
  }, [agentId, storageKey]);
  const add = (files: File[]) => {
    if (controller.current || restoring || !files.length) return;
    if (itemsRef.current.length + files.length > MAX_ATTACHMENTS) {
      setError(attachmentCountError);
      return;
    }
    if (files.some((file) => file.size > MAX_ATTACHMENT_BYTES)) {
      setError("Eine Datei darf höchstens 25 MiB groß sein.");
      return;
    }
    if (
      itemsRef.current.reduce(
        (size, item) =>
          size + (item.file ? item.file.size : item.uploaded.size),
        0,
      ) +
        files.reduce((size, file) => size + file.size, 0) >
      MAX_ATTACHMENT_TOTAL
    ) {
      setError("Anhänge dürfen zusammen höchstens 100 MiB groß sein.");
      return;
    }
    const next = files.map((file) =>
      withPreview(agentId, { id: newResourceId(), file }),
    );
    replaceItems([...itemsRef.current, ...next]);
    setError("");
  };
  const remove = (id: string) => {
    if (controller.current) return;
    const item = itemsRef.current.find((item) => item.id === id);
    if (item) releasePreview(item);
    replaceItems(itemsRef.current.filter((item) => item.id !== id));
    setError("");
  };
  const clear = () => {
    itemsRef.current.forEach(releasePreview);
    replaceItems([]);
    setError("");
  };
  const upload = async (targetId = agentId): Promise<Attachment[] | null> => {
    if (controller.current || restoring) return null;
    if (!itemsRef.current.length) return [];
    if (itemsRef.current.length > MAX_ATTACHMENTS) {
      setError(attachmentCountError);
      return null;
    }
    if (
      itemsRef.current.reduce(
        (size, item) =>
          size + (item.file ? item.file.size : item.uploaded.size),
        0,
      ) > MAX_ATTACHMENT_TOTAL
    ) {
      setError("Anhänge dürfen zusammen höchstens 100 MiB groß sein.");
      return null;
    }
    const abort = new AbortController();
    controller.current = abort;
    setUploading(true);
    setProgress(0);
    setError("");
    // A cold VM can take longer than ordinary GraphQL requests. Cancellation
    // still reaches the upload and provisioner, and retries keep the same IDs.
    const timeout = setTimeout(() => abort.abort(), 180000);
    try {
      await pendingSave.current;
      abort.signal.throwIfAborted();
      const results: Attachment[] = [];
      for (const item of itemsRef.current) {
        const uploaded = item.file
          ? (item.uploaded ??
            (await api.uploadAttachment(
              targetId,
              item.id,
              item.file,
              abort.signal,
            )))
          : item.uploaded;
        if (abort.signal.aborted || !alive.current) return null;
        results.push(uploaded);
        itemsRef.current = itemsRef.current.map((entry) =>
          entry.id === item.id ? { ...entry, uploaded } : entry,
        );
        setItems(itemsRef.current);
        setProgress(results.length);
      }
      return results;
    } catch (cause) {
      if (alive.current)
        setError(
          abort.signal.aborted
            ? "Upload abgebrochen. Entwurf und Anhänge bleiben erhalten."
            : (cause as Error).message,
        );
      return null;
    } finally {
      clearTimeout(timeout);
      controller.current = null;
      if (alive.current) setUploading(false);
    }
  };
  const paste = (event: ClipboardEvent<HTMLTextAreaElement>) => {
    if (restoring) return;
    const files = Array.from(event.clipboardData.files);
    if (files.length) {
      event.preventDefault();
      add(files);
      return;
    }
    const text = event.clipboardData.getData("text/plain");
    if (largeTextPaste(text)) {
      event.preventDefault();
      add([
        new File([text], "eingefuegter-text.txt", {
          type: "text/plain;charset=utf-8",
        }),
      ]);
    }
  };
  const restore = (attachments: Attachment[]) => {
    const existing = new Set(itemsRef.current.map((item) => item.id));
    const restored = attachments
      .filter((attachment) => !existing.has(attachment.id))
      .map((uploaded) => withPreview(agentId, { id: uploaded.id, uploaded }));
    // Retain all queued attachments on edit; let the user resolve an oversized
    // merged draft rather than silently dropping files from the canceled input.
    replaceItems([...itemsRef.current, ...restored]);
    if (itemsRef.current.length > MAX_ATTACHMENTS) {
      setError(attachmentCountError);
    }
  };
  const drop = (event: DragEvent<HTMLFormElement>) => {
    if (!event.dataTransfer.types.includes("Files")) return;
    event.preventDefault();
    dragDepth.current = 0;
    setDragging(false);
    if (
      Array.from(event.dataTransfer.items).some(
        (item) => item.webkitGetAsEntry?.()?.isDirectory,
      )
    ) {
      setError("Ordner bitte als Archiv anhängen.");
      return;
    }
    add(Array.from(event.dataTransfer.files));
  };
  const dragEnter = (event: DragEvent<HTMLFormElement>) => {
    if (!event.dataTransfer.types.includes("Files")) return;
    event.preventDefault();
    dragDepth.current++;
    setDragging(true);
  };
  const dragLeave = () => {
    if (--dragDepth.current <= 0) {
      dragDepth.current = 0;
      setDragging(false);
    }
  };
  const dragOver = (event: DragEvent<HTMLFormElement>) => {
    if (event.dataTransfer.types.includes("Files")) {
      event.preventDefault();
      event.dataTransfer.dropEffect = "copy";
    }
  };
  return {
    items,
    error: error || storageError,
    saving,
    restoring,
    uploading,
    progress,
    dragging,
    add,
    remove,
    clear,
    upload,
    restore,
    paste,
    drop,
    dragEnter,
    dragLeave,
    dragOver,
    cancel: () => controller.current?.abort(),
  };
}
