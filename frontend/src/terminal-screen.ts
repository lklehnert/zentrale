// Browser adapter for the WTerm renderer and the Rust session.
import { loadRust } from "./rust";
import { WTerm } from "@wterm/dom";
import style from "@wterm/dom/css?url";
import { loadTerminalCore } from "./terminal-core";
import { terminalConnectionError } from "./terminal-connection";
import {
  terminalStartupLabels,
  isTerminalStartupPhase,
} from "./terminal-startup";

export function isMacOptionInput(event: KeyboardEvent): boolean {
  if (!event.altKey || event.ctrlKey || event.metaKey) return false;
  // Karabiner's Neo2 rule also starts a dead-key sequence with this
  // chord. Browsers can identify the key as PageDown instead of Dead.
  return (
    event.key === "Dead" ||
    (event.key === "PageDown" && event.shiftKey) ||
    /^[^\p{C}]$/u.test(event.key)
  );
}

function terminalURL(
  projectId: string,
  agentId: string,
  cols: number,
  rows: number,
) {
  const preview =
    (globalThis as typeof globalThis & { __ZENTRALE_PREVIEW_BASE__?: string })
      .__ZENTRALE_PREVIEW_BASE__ ?? "/";
  const target = projectId
    ? encodeURIComponent(projectId)
    : "chat/" + encodeURIComponent(agentId);
  const url = new URL(
    `${preview.replace(/\/?$/, "/")}terminal/${target}`,
    location.origin,
  );
  url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
  if (projectId && agentId) url.searchParams.set("agent", agentId);
  url.searchParams.set("cols", String(Math.min(500, Math.max(2, cols))));
  url.searchParams.set("rows", String(Math.min(300, Math.max(2, rows))));
  return url;
}

export function mountTerminal(
  element: HTMLElement,
  projectId: string,
  agentId: string,
  inputLabel: string,
  notify: (state: string, detail: string) => void,
  request: typeof fetch = fetch,
) {
  const diagnosis = new AbortController();
  const { signal } = diagnosis;
  let screen: WTerm | undefined;
  let frame = 0;
  let shell:
    | {
        free(): void;
        resume(): void;
        input(text: string): void;
        resize(cols: number, rows: number): void;
      }
    | undefined;
  const dispose = () => {
    diagnosis.abort();
    cancelAnimationFrame(frame);
    shell?.free();
    shell = undefined;
    screen?.destroy();
  };
  const update = (state: string, detail: string) => {
    if (signal.aborted) return;
    if (state === "diagnose") {
      void terminalConnectionError(new URL(detail), signal, request).then(
        (message) => update("error", message),
      );
      return;
    }
    notify(state, detail);
    if (state === "ready" && screen) {
      screen.fit();
      shell?.resize(screen.cols, screen.rows);
      screen.focus();
    }
  };
  const load = async () => {
    if (!document.getElementById("wterm-style")) {
      const link = document.createElement("link");
      link.id = "wterm-style";
      link.rel = "stylesheet";
      link.href = style;
      document.head.append(link);
    }
    const [rust, core] = await Promise.all([loadRust(), loadTerminalCore()]);
    if (signal.aborted) return;
    const encoder = new TextEncoder();
    const send = (bytes: Uint8Array) => {
      for (let i = 0; shell && i < bytes.length; i += 16384) {
        shell.input(btoa(String.fromCharCode(...bytes.subarray(i, i + 16384))));
      }
    };
    const resize = () => {
      if (screen) shell?.resize(screen.cols, screen.rows);
    };
    const resume = () => shell?.resume();
    document.addEventListener("visibilitychange", resume, { signal });
    window.addEventListener("pageshow", resume, { signal });
    screen = new WTerm(element, {
      core,
      autoResize: true,
      scrollbackLines: 2000,
      webmcp: false,
      onData: (text) => send(encoder.encode(text)),
      onBinary: send,
      onResize: () => {
        cancelAnimationFrame(frame);
        frame = requestAnimationFrame(resize);
      },
    });
    await screen.init();
    if (!signal.aborted) {
      element.querySelector("textarea")?.setAttribute("aria-label", inputLabel);
      screen.fit();
      shell = rust.Shell.open(
        terminalURL(projectId, agentId, screen.cols, screen.rows),
        update,
        (bytes: Uint8Array) => screen?.write(bytes),
      );
    }
  };
  void load().catch(() =>
    update("error", "Terminal konnte nicht initialisiert werden."),
  );
  return dispose;
}

export function openTerminal(
  dialog: HTMLDialogElement,
  project: string,
  agent: string,
) {
  const screen = dialog.querySelector("section")!;
  const status = dialog.querySelector("output")!;
  const retry = dialog.querySelector("button")!;
  const keyboard = (event: KeyboardEvent) => {
    const mac = navigator.platform.startsWith("Mac");
    if (mac && isMacOptionInput(event)) event.stopPropagation();
    if (
      event.altKey &&
      event.shiftKey &&
      event.ctrlKey === mac &&
      !event.metaKey &&
      !event.isComposing &&
      event.code === "KeyT"
    ) {
      event.preventDefault();
      event.stopPropagation();
      dialog.close();
    }
  };
  dialog.addEventListener("keydown", keyboard, true);
  dialog.oncancel = (event) => event.preventDefault();
  let end: (() => void) | undefined;
  const start = () => {
    end?.();
    retry.hidden = true;
    status.textContent = terminalStartupLabels.starting;
    end = mountTerminal(
      screen,
      project,
      agent,
      "Terminal-Eingabe",
      (state, detail) => {
        retry.hidden = state !== "closed" && state !== "error";
        if (state === "phase" && isTerminalStartupPhase(detail))
          status.textContent = terminalStartupLabels[detail];
        if (state === "error") status.textContent = detail;
        if (state === "ready") status.textContent = "Verbunden";
        if (state === "closed")
          status.textContent = "Terminal beendet · Exit-Code " + detail;
      },
    );
  };
  retry.onclick = start;
  dialog.onclose = () => {
    end?.();
    dialog.removeEventListener("keydown", keyboard, true);
    dialog.onclose = dialog.oncancel = retry.onclick = null;
  };
  if (dialog.open) start();
}
