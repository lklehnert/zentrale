// A fresh instance without host imports for each drawing. Never insert
// generated markup into the page.
self.onmessage = ({ data: { module, source, mode } }) => {
  const renderer = new WebAssembly.Instance(module, {}).exports;
  const bytes = new TextEncoder().encode(source);
  const input = renderer.input(bytes.byteLength);
  if (!input) throw new Error("Invalid TikZ input");
  new Uint8Array(renderer.memory.buffer, input, bytes.byteLength).set(bytes);
  const output = renderer.render(mode);
  const width = renderer.width();
  const height = renderer.height();
  if (!output || width < 1 || height < 1 || width > 1728 || height > 1088)
    throw new Error("Invalid TikZ image");
  const pixels = new Uint8Array(renderer.memory.buffer, output, width * height * 4).slice();
  self.postMessage([width, height, pixels, renderer.baseline()], [pixels.buffer]);
};
