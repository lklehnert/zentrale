import { gzipSync, strFromU8 } from "fflate";

self.onmessage = ({ data }: MessageEvent<Uint8Array>) => {
  const compressed = gzipSync(data, { level: 9, mtime: 0 });
  self.postMessage(btoa(strFromU8(compressed, true)));
};
