import { useEffect, useState } from "react";
import { loadRust } from "./rust";

let ready: Awaited<ReturnType<typeof loadRust>> | undefined;

// File cards keep their download action while the shared viewer loads.
export function usePreviewType(
  name: string,
  mime?: string,
): string | undefined {
  const [rust, setRust] = useState(ready);
  useEffect(() => {
    if (rust) return;
    let active = true;
    void loadRust()
      .then((module) => {
        ready = module;
        if (active) setRust(module);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [rust]);
  return rust?.preview_type(name, mime);
}
