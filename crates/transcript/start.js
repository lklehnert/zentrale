(async () => {
  function inflate(id) {
    const node = document.getElementById(id);
    const bytes = Uint8Array.fromBase64
      ? Uint8Array.fromBase64(node.textContent)
      : Uint8Array.from(atob(node.textContent), (ch) => ch.charCodeAt(0));
    const input = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
    return new Response(input);
  }
  await wasm_bindgen({ module_or_path: await inflate("runtime").arrayBuffer() });
  wasm_bindgen.render(await inflate("transcript-data").text());
})().catch(() => {
  document.querySelector("main").textContent = "Der Export konnte nicht geöffnet werden.";
});
