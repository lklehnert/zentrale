import type { Attachment } from "./attachments";
import { newResourceId } from "./resource-id";

export type DraftFile =
  | { id: string; file: File; uploaded?: Attachment }
  | { id: string; file?: never; uploaded: Attachment };

type SavedFiles = { files: DraftFile[]; savedAt: number };
const storeName = "attachments";
let database: Promise<IDBDatabase> | undefined;

function openDraftFiles() {
  database ??= new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open("zentrale-drafts", 1);
    request.onupgradeneeded = () => {
      request.result
        .createObjectStore(storeName)
        .createIndex("savedAt", "savedAt");
    };
    request.onerror = () => reject(request.error);
    request.onblocked = () => reject(new Error("Draft storage is blocked"));
    request.onsuccess = () => {
      const db = request.result;
      db.onversionchange = () => {
        db.close();
        database = undefined;
      };
      resolve(db);

      // Closed tabs cannot reliably clean up their own files.
      const cutoff = Date.now() - 30 * 24 * 60 * 60 * 1000;
      const expired = db
        .transaction(storeName, "readwrite")
        .objectStore(storeName)
        .index("savedAt")
        .openCursor(IDBKeyRange.upperBound(cutoff));
      expired.onsuccess = () => {
        expired.result?.delete();
        expired.result?.continue();
      };
    };
  }).catch((error) => {
    database = undefined;
    throw error;
  });
  return database;
}

export function savedDraftFileId(key: string) {
  try {
    return sessionStorage.getItem(key);
  } catch {
    return null;
  }
}

export async function readDraftFiles(id: string): Promise<DraftFile[]> {
  const db = await openDraftFiles();
  return new Promise((resolve, reject) => {
    const request = db.transaction(storeName).objectStore(storeName).get(id);
    request.onsuccess = () => {
      const saved = request.result as SavedFiles | undefined;
      if (saved) resolve(saved.files);
      else reject(new Error("Missing draft files"));
    };
    request.onerror = () => reject(request.error);
  });
}

export async function saveDraftFiles(key: string, files: DraftFile[]) {
  let id = sessionStorage.getItem(key);
  if (files.length === 0) {
    if (!id) return;
    sessionStorage.removeItem(key);
  } else if (!id) {
    id = newResourceId();
    sessionStorage.setItem(key, id);
  }

  const db = await openDraftFiles();
  return new Promise<void>((resolve, reject) => {
    const transaction = db.transaction(storeName, "readwrite");
    const store = transaction.objectStore(storeName);
    transaction.oncomplete = () => resolve();
    transaction.onabort = () => reject(transaction.error);
    if (files.length === 0) store.delete(id);
    else store.put({ files, savedAt: Date.now() } satisfies SavedFiles, id);
  });
}
