import init from "./zentrale_web.js";

try {
  await init();
} catch (error) {
  console.error(error);
  document.querySelector("#startup").firstChild.textContent =
    "Webansicht konnte nicht starten. ";
}
