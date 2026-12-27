import { WTerm } from "@wterm/dom";
import style from "@wterm/dom/css?url";
import { loadTerminalCore } from "./terminal-core";

export async function createRenderer(
  element: HTMLElement,
  input: (bytes: Uint8Array) => void,
  size: () => void,
  signal: AbortSignal,
) {
  if (!document.getElementById("wterm-style")) {
    const link = document.createElement("link");
    link.id = "wterm-style";
    link.rel = "stylesheet";
    link.href = style;
    document.head.append(link);
  }
  const core = await loadTerminalCore();
  signal.throwIfAborted();
  const encoder = new TextEncoder();
  const screen = new WTerm(element, {
    core,
    autoResize: true,
    scrollbackLines: 2000,
    webmcp: false,
    onData: (text) => input(encoder.encode(text)),
    onBinary: input,
    onResize: size,
  });
  try {
    await screen.init();
    signal.throwIfAborted();
    return screen;
  } catch (error) {
    screen.destroy();
    throw error;
  }
}
