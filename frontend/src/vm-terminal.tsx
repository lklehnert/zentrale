import { useEffect, useRef, useState } from "react";

import {
  FullscreenDialog,
  FullscreenDialogAction,
  FullscreenDialogHeader,
  FullscreenLoading,
} from "./fullscreen-dialog";
import { useAPI } from "./api";
import { useRoute } from "./navigation";
import { useI18n } from "./preferences";
import { RepositoryConnection } from "./repository-connection";
import { mountTerminal, isMacOptionInput } from "./terminal-screen";
import {
  isTerminalStartupPhase,
  terminalStartupLabels,
  type TerminalStartupPhase,
} from "./terminal-startup";

type State = "starting" | "ready" | "closed" | "error";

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

  const { page, projectId: routeId } = useRoute();
  useEffect(
    () =>
      api.suspendConversation(
        page === "projects" ? routeId : "",
        page === "chats" ? routeId : agentId,
      ),
    [api, page, routeId, agentId],
  );

  useEffect(() => {
    host.current?.classList.toggle("theme-light", theme === "light");
    host.current
      ?.querySelector("textarea")
      ?.setAttribute("aria-label", inputLabel.current);
  }, [theme, locale]);

  useEffect(() => {
    const element = host.current;
    if (!element) return;
    element.classList.toggle("theme-light", themeRef.current === "light");
    setState("starting");
    setStartupPhase("starting");
    setError("");
    setExitCode(undefined);
    return mountTerminal(
      element,
      projectId,
      agentId,
      inputLabel.current,
      (event, detail) => {
        if (event === "phase") {
          if (isTerminalStartupPhase(detail)) setStartupPhase(detail);
          setState("starting");
        } else if (event === "ready") setState("ready");
        else if (event === "closed") {
          setExitCode(Number(detail));
          setState("closed");
        } else if (event === "error") {
          setError(detail);
          setState("error");
        }
      },
      api.fetch,
    );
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
