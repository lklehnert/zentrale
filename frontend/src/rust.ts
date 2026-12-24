// All adapters use the GPUI module. Concurrent clients share its initialization.
async function initialize() {
  const url = "/app/zentrale_web.js";
  const rust = await import(/* @vite-ignore */ url);
  await rust.default();
  return rust;
}

let loading: ReturnType<typeof initialize> | undefined;
export function loadRust() {
  return (loading ??= initialize().catch((error) => {
    loading = undefined;
    throw error;
  }));
}
