import init, { start } from "./zentrale_web.js";

if (window.top === window && window.isSecureContext && "serviceWorker" in navigator) {
  navigator.serviceWorker.register("/pwa-sw.js").catch(console.warn);
}

try {
  await init();
  await start();
} catch (error) {
  console.error(error);
  document.querySelector("#startup").firstChild.textContent =
    "Webansicht konnte nicht starten. ";
}
