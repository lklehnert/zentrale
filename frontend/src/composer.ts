import { useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { flushSync } from "react-dom";
import { composerCommand } from "./composer-commands";
import { loadRust } from "./rust";

type Composer = {
  read(): string | undefined;
  edit(text: string): void;
  key(
    event: Event,
    snapshot: () => string,
    change: (text: string) => void,
  ): void;
  free(): void;
};

export function useComposer(
  account: string | undefined,
  owner: string,
  snapshot: () => [string[][], string[][], boolean],
) {
  const [prompt, setPrompt] = useState("");
  const editor = useRef<Composer | null>(null);
  const typed = useRef<string | null>(null);
  const recall = useRef<(() => void) | null>(null);
  useLayoutEffect(() => {
    let active = true;
    typed.current = null;
    setPrompt("");
    void loadRust()
      .then((rust) => {
        if (!active) return;
        const composer: Composer = new rust.Composer(account ?? "", owner);
        editor.current = composer;
        if (typed.current !== null) composer.edit(typed.current);
        else {
          const saved = composer.read();
          if (saved) {
            setPrompt(saved);
            recall.current = null;
          }
        }
        recall.current?.();
        recall.current = null;
      })
      .catch(() => {
        /* Keep the editable in-memory value if loading fails. */
      });
    return () => {
      active = false;
      recall.current = null;
      editor.current?.free();
      editor.current = null;
    };
  }, [account, owner]);

  return {
    prompt,
    edit(text: string) {
      recall.current = null;
      typed.current = text;
      if (editor.current) editor.current.edit(text);
      else if (account && owner) {
        // A navigation can finish before the Wasm module has even arrived.
        // Match the native tab key for this short bootstrap window.
        try {
          const key = ["zentrale:draft", account, "prompt", owner].join(":");
          if (text && composerCommand(text)?.command.name !== "side")
            sessionStorage.setItem(key, text);
          else sessionStorage.removeItem(key);
        } catch {
          /* The in-memory editor remains available. */
        }
      }
      setPrompt(text);
    },
    navigate(event: KeyboardEvent<HTMLTextAreaElement>) {
      if (event.defaultPrevented) return;
      const { nativeEvent, currentTarget: field } = event;
      const navigate = () =>
        editor.current?.key(
          nativeEvent,
          () => JSON.stringify(snapshot()),
          (text) => flushSync(() => setPrompt(text)),
        );
      if (editor.current) navigate();
      else if (event.key === "ArrowUp" && !field.value)
        recall.current = () => {
          if (field.matches(":focus") && !field.value) navigate();
        };
    },
  };
}
