import { WTerm } from "@wterm/dom";
import { useEffect, useRef, useState } from "react";
import "@wterm/dom/css";

import {
  FullscreenDialog,
  FullscreenDialogAction,
  FullscreenDialogHeader,
  FullscreenLoading,
} from "./fullscreen-dialog";
import { useAPI } from "./api";
import { useI18n } from "./preferences";
import { RepositoryConnection } from "./repository-connection";
import {
  TerminalHeartbeat,
  TerminalInputQueue,
  terminalConnectionError,
  terminalHeartbeatInterval,
} from "./terminal-connection";
import { loadTerminalCore } from "./terminal-core";
import {
  isTerminalStartupPhase,
  terminalStartupLabels,
  type TerminalStartupPhase,
} from "./terminal-startup";

type State = "starting" | "ready" | "closed" | "error";

function isMacOptionInput(event: KeyboardEvent): boolean {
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
  const url = new URL(
    `${preview.replace(/\/?$/, "/")}terminal/${encodeURIComponent(projectId)}`,
    location.origin,
  );
  url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
  if (agentId) url.searchParams.set("agent", agentId);
  url.searchParams.set("cols", String(Math.min(500, Math.max(2, cols))));
  url.searchParams.set("rows", String(Math.min(300, Math.max(2, rows))));
  return url;
}

export default function VMTerminal({
  projectId,
  projectName,
  agentId,
  hasRepository,
  onClose,
}: {
  projectId: string;
  projectName: string;
  agentId: string;
  hasRepository: boolean;
  onClose: () => void;
}) {
  const { t, theme, locale } = useI18n();
  const api = useAPI();
  const macKeyboard = navigator.platform.startsWith("Mac");
  const closeShortcut = macKeyboard ? "Control+Alt+Shift+T" : "Alt+Shift+T";
  const host = useRef<HTMLDivElement>(null);
  const themeRef = useRef(theme);
  themeRef.current = theme;
  const inputLabel = useRef(t("Terminal-Eingabe"));
  inputLabel.current = t("Terminal-Eingabe");
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<State>("starting");
  const [startupPhase, setStartupPhase] =
    useState<TerminalStartupPhase>("starting");
  const [error, setError] = useState("");
  const [exitCode, setExitCode] = useState<number>();
  const [checkingRepository, setCheckingRepository] = useState(false);

  useEffect(() => api.suspendConversation(projectId), [api, projectId]);

  useEffect(() => {
    host.current?.classList.toggle("theme-light", theme === "light");
    host.current
      ?.querySelector("textarea")
      ?.setAttribute("aria-label", inputLabel.current);
  }, [theme, locale]);

  useEffect(() => {
    const element = host.current;
    if (!element) return;
    let disposed = false;
    let ready = false;
    let opened = false;
    let established = false;
    let finished = false;
    const sessionId = crypto.randomUUID();
    let cursor = 0;
    const input = new TerminalInputQueue();
    const diagnosis = new AbortController();
    let socket: WebSocket | undefined;
    let terminal: WTerm | undefined;
    let resizeFrame = 0;
    let heartbeatTimer: ReturnType<typeof setInterval> | undefined;
    let retryTimer: ReturnType<typeof setTimeout> | undefined;
    let disconnectedAt: number | undefined;
    let retryDelay = 500;
    const heartbeat = new TerminalHeartbeat(performance.now());
    const stopHeartbeat = () => clearInterval(heartbeatTimer);
    const encoder = new TextEncoder();
    const fail = (message: string) => {
      if (disposed || finished) return;
      finished = true;
      ready = false;
      stopHeartbeat();
      clearTimeout(retryTimer);
      setError(message);
      setState("error");
      socket?.close();
    };
    const reconnect = () => {
      if (disposed || finished || retryTimer) return;
      ready = false;
      stopHeartbeat();
      disconnectedAt ??= performance.now();
      if (performance.now() - disconnectedAt >= 14 * 60 * 1000) {
        fail("Terminal-Verbindung wurde unerwartet unterbrochen.");
        return;
      }
      setState("starting");
      setStartupPhase("connecting");
      retryTimer = setTimeout(() => {
        retryTimer = undefined;
        connect();
      }, retryDelay);
      retryDelay = Math.min(5000, retryDelay * 2);
    };
    const probe = () => {
      if (disposed || finished || socket?.readyState !== WebSocket.OPEN) return;
      if (!heartbeat.check(performance.now(), document.hidden)) {
        socket.close();
        reconnect();
        return;
      }
      try {
        socket.send(JSON.stringify({ type: "ping" }));
      } catch {
        socket.close();
        reconnect();
      }
    };
    const resume = () => {
      if (document.hidden) return;
      heartbeat.acknowledge(performance.now());
      probe();
    };
    document.addEventListener("visibilitychange", resume);
    window.addEventListener("pageshow", resume);
    const sendPending = () => {
      const current = socket;
      if (!ready || current?.readyState !== WebSocket.OPEN) return;
      try {
        input.send((frame) => current.send(frame));
      } catch {
        current.close();
        reconnect();
      }
    };
    const send = (frame: Record<string, unknown>) => {
      if (!established || disposed || finished) return;
      if (!input.enqueue(frame)) {
        fail("Zu viele ausstehende Terminal-Eingaben. Verbindung beendet.");
        return;
      }
      sendPending();
    };
    const sendBytes = (bytes: Uint8Array) => {
      for (
        let offset = 0;
        !finished && offset < bytes.byteLength;
        offset += 16384
      ) {
        const chunk = bytes.subarray(offset, offset + 16384);
        send({
          type: "input",
          encoding: "base64",
          data: btoa(String.fromCharCode(...chunk)),
        });
      }
    };
    const sendResize = () => {
      if (!ready || disposed || !terminal) return;
      send({
        type: "resize",
        cols: Math.min(500, Math.max(2, terminal.cols)),
        rows: Math.min(300, Math.max(2, terminal.rows)),
      });
    };
    const connect = () => {
      const screen = terminal;
      if (disposed || finished || !screen) return;
      const url = terminalURL(projectId, agentId, screen.cols, screen.rows);
      url.searchParams.set("session", sessionId);
      url.searchParams.set("cursor", String(cursor));
      const current = new WebSocket(url);
      socket = current;
      current.binaryType = "arraybuffer";
      current.onopen = () => {
        if (disposed || current !== socket) return;
        opened = true;
        heartbeat.acknowledge(performance.now());
        stopHeartbeat();
        heartbeatTimer = setInterval(probe, terminalHeartbeatInterval);
        probe();
      };
      current.onmessage = (event: MessageEvent<string | ArrayBuffer>) => {
        if (disposed || finished || current !== socket) return;
        if (event.data instanceof ArrayBuffer) {
          cursor += event.data.byteLength;
          screen.write(new Uint8Array(event.data));
          return;
        }
        try {
          const message = JSON.parse(event.data);
          if (message.type === "pong") {
            heartbeat.acknowledge(performance.now());
          } else if (message.type === "ack") {
            if (!input.acknowledge(message.sequence)) {
              fail("Ungültige Antwort der Terminal-Verbindung.");
              return;
            }
            sendPending();
          } else if (message.type === "status" && message.status === "ready") {
            established = true;
            ready = true;
            disconnectedAt = undefined;
            retryDelay = 500;
            setState("ready");
            input.resume();
            sendPending();
            screen.fit();
            sendResize();
            screen.focus();
          } else if (
            message.type === "status" &&
            !ready &&
            isTerminalStartupPhase(message.status)
          ) {
            setStartupPhase(message.status);
          } else if (message.type === "error") {
            fail(
              typeof message.message === "string"
                ? message.message
                : "Terminal-Verbindung fehlgeschlagen.",
            );
          } else if (message.type === "exit") {
            if (!Number.isInteger(message.code)) {
              fail("Terminal-Verbindung wurde unerwartet unterbrochen.");
              return;
            }
            finished = true;
            ready = false;
            stopHeartbeat();
            setExitCode(message.code);
            setState("closed");
            current.close();
          }
        } catch {
          fail("Ungültige Antwort der Terminal-Verbindung.");
        }
      };
      current.onerror = () => {
        if (disposed || finished || current !== socket) return;
        if (opened) {
          current.close();
          reconnect();
          return;
        }
        fail("Terminal-Verbindung fehlgeschlagen.");
        void terminalConnectionError(url, diagnosis.signal, api.fetch).then(
          (message) => {
            if (!disposed) setError(message);
          },
        );
      };
      current.onclose = () => {
        if (!disposed && !finished && current === socket) reconnect();
      };
    };
    element.classList.toggle("theme-light", themeRef.current === "light");
    setState("starting");
    setStartupPhase("starting");
    setError("");
    setExitCode(undefined);
    void (async () => {
      const core = await loadTerminalCore();
      if (disposed) return;
      terminal = new WTerm(element, {
        core,
        autoResize: true,
        scrollbackLines: 2000,
        webmcp: false,
        onData: (data) => sendBytes(encoder.encode(data)),
        onBinary: sendBytes,
        onResize: () => {
          cancelAnimationFrame(resizeFrame);
          resizeFrame = requestAnimationFrame(sendResize);
        },
      });
      await terminal.init();
      if (!disposed) {
        element
          .querySelector("textarea")
          ?.setAttribute("aria-label", inputLabel.current);
        terminal.fit();
        connect();
      }
    })().catch(() => fail("Terminal konnte nicht initialisiert werden."));
    return () => {
      disposed = true;
      diagnosis.abort();
      stopHeartbeat();
      clearTimeout(retryTimer);
      document.removeEventListener("visibilitychange", resume);
      window.removeEventListener("pageshow", resume);
      ready = false;
      cancelAnimationFrame(resizeFrame);
      if (socket) {
        if (socket.readyState === WebSocket.OPEN)
          socket.send(JSON.stringify({ type: "close" }));
        socket.onopen = null;
        socket.onmessage = null;
        socket.onerror = null;
        socket.onclose = null;
        socket.close();
      }
      terminal?.destroy();
    };
  }, [api, projectId, agentId, attempt]);

  const status =
    state === "starting"
      ? terminalStartupLabels[startupPhase]
      : state === "ready"
        ? "Verbunden"
        : state === "error"
          ? "Verbindung fehlgeschlagen"
          : "Terminal-Verbindung beendet";
  return (
    <FullscreenDialog
      className="vm-terminal-dialog"
      keyboardDismissDisabled
      onClose={onClose}
    >
      <div
        className="flex h-full min-h-0 flex-col"
        onKeyDownCapture={(event) => {
          if (
            macKeyboard &&
            event.target instanceof HTMLTextAreaElement &&
            host.current?.contains(event.target) &&
            isMacOptionInput(event.nativeEvent)
          ) {
            // WTerm handles the textarea's input and composition events.
            // Leave the browser's text insertion intact by stopping only
            // keydown, which WTerm would encode as a terminal shortcut.
            event.stopPropagation();
            return;
          }
          if (
            event.altKey &&
            event.shiftKey &&
            event.ctrlKey === macKeyboard &&
            !event.metaKey &&
            !event.nativeEvent.isComposing &&
            event.code === "KeyT"
          ) {
            event.preventDefault();
            event.stopPropagation();
            onClose();
          }
        }}
      >
        <FullscreenDialogHeader
          title={t("VM-Terminal")}
          subtitle={
            <>
              {projectName}
              {state !== "starting" && (
                <>
                  {" · "}
                  <span role="status">
                    {t(status)}
                    {exitCode !== undefined &&
                      ` · ${t("Exit-Code")} ${exitCode}`}
                  </span>
                </>
              )}
            </>
          }
          onClose={onClose}
          closeShortcut={closeShortcut}
          actions={
            <>
              {(state === "closed" || state === "error") && (
                <FullscreenDialogAction
                  icon="refresh"
                  label={t("Erneut verbinden")}
                  onPress={() => setAttempt((value) => value + 1)}
                />
              )}
              {agentId && hasRepository && (
                <FullscreenDialogAction
                  icon="git"
                  label={t("Git-Verbindung prüfen")}
                  onPress={() => setCheckingRepository(true)}
                />
              )}
            </>
          }
        />
        {error && (
          <p
            role="alert"
            className="shrink-0 break-words bg-danger-soft p-3 text-sm text-danger-soft-foreground"
          >
            {t(error)}
          </p>
        )}
        {(state === "closed" || state === "error") && (
          <p className="shrink-0 px-3 py-2 text-xs text-muted">
            {t(
              "Erneut verbinden startet eine neue Shell. Eingaben werden nicht wiederholt.",
            )}
          </p>
        )}
        <div className="relative min-h-0 flex-1 overflow-hidden">
          <div
            ref={host}
            role="group"
            aria-label={t("Terminal-Ein- und Ausgabe")}
            className="vm-terminal-screen"
          />
          {state === "starting" && (
            <FullscreenLoading label={t(status)} showLabel />
          )}
        </div>
        {checkingRepository && (
          <RepositoryConnection
            agentId={agentId}
            onClose={() => setCheckingRepository(false)}
          />
        )}
      </div>
    </FullscreenDialog>
  );
}
