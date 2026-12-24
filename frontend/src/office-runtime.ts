// Browser I/O for the Rust viewer. Transfer worker buffers without copying them through WASM.
import { MAX_ATTACHMENT_BYTES } from "./attachments";
import { officeConverter, officeFontData } from "./office-wasm";

type ConvertedDocument = {
  binary: ArrayBuffer;
  images: [name: string, type: string, data: ArrayBuffer][];
};

async function documentBytes(source: string | File, signal: AbortSignal) {
  if (source instanceof File) {
    if (source.size > MAX_ATTACHMENT_BYTES)
      throw new Error("Office document exceeds preview limit");
    return source.arrayBuffer();
  }
  if (new URL(source, location.href).origin !== location.origin)
    throw new Error("Invalid Office document source");
  const response = await fetch(source, { signal, redirect: "error" });
  if (!response.ok || !response.body) throw new Error("Office download failed");

  const chunks = [];
  let size = 0;
  const reader = response.body.getReader();
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;

    size += value.byteLength;
    if (size > MAX_ATTACHMENT_BYTES) {
      await reader.cancel();
      throw new Error("Office document exceeds preview limit");
    }
    chunks.push(value);
  }

  return new Blob(chunks).arrayBuffer();
}

let officeRoot: Promise<URL> | undefined;

export function officeAssets() {
  const root = new URL("/office/", location.href);
  return (officeRoot ??= fetch(new URL("VERSION", root), { cache: "no-cache" })
    .then(async (response) => {
      if (!response.ok) return root;
      const version = (await response.text()).trim();
      return /^[a-f0-9]{20}$/.test(version)
        ? new URL(`${version}/`, root)
        : root;
    })
    .catch(() => {
      officeRoot = undefined;
      return root;
    }));
}

export async function convertOfficeFile(
  source: string | File,
  extension: string,
  request: AbortController,
): Promise<ConvertedDocument> {
  let worker: Worker | undefined;
  try {
    return await new Promise((resolve, reject) => {
      request.signal.addEventListener(
        "abort",
        () => reject(request.signal.reason),
        { once: true },
      );
      const runtime = officeAssets().then(async (root) => {
        request.signal.throwIfAborted();
        const converter = new Worker(new URL("x2t/preview-worker.js", root));
        worker = converter;
        converter.onerror = reject;
        converter.onmessage = ({ data }) => {
          if (data.binary instanceof ArrayBuffer) resolve(data);
          else reject(new Error("Office conversion failed"));
        };
        return { converter, module: await officeConverter(root) };
      });
      void Promise.all([runtime, documentBytes(source, request.signal)])
        .then(async ([{ converter, module }, bytes]) => {
          if (extension === "xlsx") {
            const { prepareXlsxPreview } = await import("./xlsx-preview");
            request.signal.throwIfAborted();
            bytes = prepareXlsxPreview(bytes);
          }
          request.signal.throwIfAborted();
          converter.postMessage({ extension, bytes, module }, [bytes]);
        })
        .catch(reject);
    });
  } finally {
    worker?.terminate();
  }
}

export function invalidateOfficeAssets() {
  officeRoot = undefined;
}

export async function fonts() {
  return officeFontData(await officeAssets());
}

export function display(
  child: Window,
  { binary, images }: ConvertedDocument,
  init: string,
  open: string,
) {
  child.postMessage(
    { type: "zentrale:office-images", images },
    "*",
    images.map((image) => image[2]),
  );
  child.postMessage(init, "*");
  child.postMessage(open, "*");
  child.postMessage({ command: "openDocumentFromBinary", data: binary }, "*", [
    binary,
  ]);
}
