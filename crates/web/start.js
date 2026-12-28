if (window.top === window && window.isSecureContext && "serviceWorker" in navigator) {
  navigator.serviceWorker.register("/pwa-sw.js").catch(console.warn);
}

try {
  const status = fetch("/api", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ query: "status" }),
    cache: "no-store",
    redirect: "error",
  }).then(response => response.ok ? response.text() : undefined).catch(() => undefined);
  const web = import("./zentrale_web.js").then(async module => {
    await module.default();
    return module;
  });
  const [module, session] = await Promise.all([web, status]);
  await module.start(session);
} catch (error) {
  console.error(error);
  document.querySelector("#startup").firstChild.textContent =
    "Webansicht konnte nicht starten. ";
}
