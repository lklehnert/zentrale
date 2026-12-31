// One drawing per worker. The WASM instance has no host imports and the only
// output is a bounded, opaque BGRA image. Never insert generated markup.
self.onmessage = ({ data: { module, source } }) => {
  const renderer = new WebAssembly.Instance(module, {}).exports;
  const bytes = new TextEncoder().encode(source);
  const input = renderer.input(bytes.byteLength);
  if (!input) throw new Error("Invalid TikZ input");
  new Uint8Array(renderer.memory.buffer, input, bytes.byteLength).set(bytes);
  const output = renderer.render();
  const width = renderer.width();
  const height = renderer.height();
  if (!output || width < 1 || height < 1 || width > 1728 || height > 1088)
    throw new Error("Invalid TikZ image");
  const pixels = new Uint8Array(renderer.memory.buffer, output, width * height * 4).slice();
  self.postMessage([width, height, pixels], [pixels.buffer]);
};
