const officeFontsWasm = "sdkjs/common/libfont/engine/fonts.wasm";
const converterWasm = "x2t/x2t.wasm";
const cacheName = "zentrale-office-wasm";
const versionedPath = /^\/office\/[0-9a-f]{20}\//;

let fontData: { url: string; value: Promise<ArrayBuffer> } | undefined;
let converter: { url: string; value: Promise<WebAssembly.Module> } | undefined;

export function officeFontData(root: URL) {
  const url = new URL(officeFontsWasm, root).href;
  if (fontData?.url === url) return fontData.value;
  const value = loadWasm(url)
    .then((response) => response.arrayBuffer())
    .catch((error) => {
      if (fontData?.value === value) fontData = undefined;
      throw error;
    });
  fontData = { url, value };
  return value;
}

export function officeConverter(root: URL) {
  const url = new URL(converterWasm, root).href;
  if (converter?.url === url) return converter.value;
  const value = loadWasm(url)
    .then((response) =>
      typeof WebAssembly.compileStreaming === "function"
        ? WebAssembly.compileStreaming(response)
        : response.arrayBuffer().then((bytes) => WebAssembly.compile(bytes)),
    )
    .catch((error) => {
      if (converter?.value === value) converter = undefined;
      throw error;
    });
  converter = { url, value };
  return value;
}

async function loadWasm(url: string) {
  const versioned = versionedPath.test(new URL(url).pathname);
  // Only cache versioned public runtime binaries, never preview documents.
  const cache = versioned
    ? await globalThis.caches?.open(cacheName).catch(() => undefined)
    : undefined;
  const cached = await cache?.match(url).catch(() => undefined);
  if (cached) return cached;

  const response = await fetch(url, {
    cache: versioned ? "force-cache" : "no-cache",
    credentials: "omit",
    redirect: "error",
  });
  if (
    !response.ok ||
    response.headers.get("content-type")?.split(";")[0] !== "application/wasm"
  ) {
    throw new Error("Office runtime download failed");
  }
  if (cache) void storeWasm(cache, url, response.clone());
  return response;
}

async function storeWasm(cache: Cache, url: string, response: Response) {
  try {
    await cache.put(url, response);
    const asset = new URL(url).pathname.replace(versionedPath, "");
    await Promise.all(
      (await cache.keys())
        .filter(
          (entry) =>
            entry.url !== url &&
            new URL(entry.url).pathname.replace(versionedPath, "") === asset,
        )
        .map((entry) => cache.delete(entry)),
    );
  } catch {
    // Private browsing or a full disk can still use the in-memory runtime.
  }
}
