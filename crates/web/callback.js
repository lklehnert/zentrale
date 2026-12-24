// Remove the one-time grant before importing any application code.
const params = new URLSearchParams(location.search);
history.replaceState(null, "", location.pathname);
try {
  const { default: init, complete_login } = await import("./zentrale_web.js");
  await init();
  await complete_login(params);
} catch {
  document.querySelector("p").textContent = "Anmeldung fehlgeschlagen. / Sign-in failed.";
}
