// This script runs inside the opaque editor frame, not in the application.
(() => {
  const params = new URL(location.href).searchParams;
  const parentOrigin = params.get("parentOrigin");
  const images = new Map();
  let fontData;
  let receiveFonts;

  window.zentraleOfficeFetchFonts = (url, options) => {
    if (!parentOrigin || params.get("sharedFonts") !== "1")
      return fetch(url, options);
    if (!fontData) {
      fontData = new Promise((resolve) => {
        receiveFonts = resolve;
        parent.postMessage(
          { type: "zentrale:office-fonts-request" },
          parentOrigin,
        );
      });
    }
    return fontData.then((bytes) =>
      bytes
        ? new Response(bytes, {
            headers: { "Content-Type": "application/wasm" },
          })
        : fetch(url, options),
    );
  };

  window.APP = {
    getImageURL(path, done) {
      const name = String(path).split("/").at(-1);
      done(images.get(name) ?? "");
    },
  };

  window.addEventListener("message", (event) => {
    if (event.source !== parent || event.origin !== parentOrigin) return;
    if (event.data?.type === "zentrale:office-fonts") {
      receiveFonts?.(event.data.bytes);
      receiveFonts = undefined;
      return;
    }
    if (event.data?.type !== "zentrale:office-images") return;

    for (const [name, type, bytes] of event.data.images) {
      const url = URL.createObjectURL(new Blob([bytes], { type }));
      images.set(name, url);
    }
  });

  window.addEventListener(
    "keydown",
    (event) => {
      if (event.key !== "Escape" || event.repeat) return;
      // Give the editor's menus and controls the first chance to handle Escape.
      setTimeout(() => {
        if (!event.defaultPrevented)
          parent.postMessage({ type: "zentrale:office-dismiss" }, parentOrigin);
      }, 0);
    },
    true,
  );
})();
