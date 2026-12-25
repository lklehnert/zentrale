import { useState } from "react";
import { composerCommand } from "./composer-commands";

// A key retains the draft across navigation and reloads in the current tab.
export function useDraft(
  key: string | null,
): [string, (value: string) => void] {
  const storageKey = key === null ? null : `zentrale:draft:${key}`;
  const [value, setValue] = useState(
    () => (storageKey ? sessionStorage.getItem(storageKey) : null) ?? "",
  );

  return [
    value,
    (next) => {
      setValue(next);
      if (!storageKey) return;
      if (next && composerCommand(next)?.command.name !== "side")
        sessionStorage.setItem(storageKey, next);
      else sessionStorage.removeItem(storageKey);
    },
  ];
}
