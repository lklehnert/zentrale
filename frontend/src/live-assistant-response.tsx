import {
  useDeferredValue,
  useEffect,
  useMemo,
  useSyncExternalStore,
} from "react";

import { useAPI } from "./api";
import { knownToolLabel } from "./activity-labels";
import type { Message } from "./generated";
import { MessageMarkdown } from "./message-markdown";
import { useI18n } from "./preferences";
import { ReasoningPreview } from "./reasoning-preview";
import { terminalStartupLabels } from "./terminal-startup";
import { WorkingIndicator } from "./working-indicator";

const phaseLabels: Record<string, string> = {
  accepted: "Nachricht übernommen …",
  goal_review: "Auto-Approver prüft den Zielabschluss …",
  policy_handover:
    "Anbieter hat die Anfrage abgelehnt; der Verlauf wird für einen neuen Anlauf verdichtet …",
  checking_ready: "Bestehende Umgebung wird geprüft …",
  ready: "Vorbereitete Umgebung ist bereit …",
  connecting: "Verbindung zur Maschine wird hergestellt …",
  retrying_connection:
    "Verbindung unterbrochen, Umgebung wird automatisch erneut geprüft …",
  waiting_pool: "Wartet auf einen freien Rechner im Pool …",
  checking_sandbox: "Sandbox wird geprüft …",
  recovering_sandbox: "Umgebung wird wiederhergestellt …",
  workspace: "Projektverzeichnis wird vorbereitet …",
  sandbox: "Sandbox wird vorbereitet …",
  waiting_runtime: terminalStartupLabels.waiting_runtime,
  selecting_environment: terminalStartupLabels.selecting_environment,
  preparing_environment: terminalStartupLabels.preparing_environment,
  vm_starting: terminalStartupLabels.vm_starting,
  vm_retrying_boot: terminalStartupLabels.vm_retrying_boot,
  vm_allocating_memory: terminalStartupLabels.vm_allocating_memory,
  vm_preparing_guest: terminalStartupLabels.vm_preparing_guest,
  vm_installing_packages: terminalStartupLabels.vm_installing_packages,
  vm_preparing_tools: terminalStartupLabels.vm_preparing_tools,
  repository: "Repository wird vorbereitet …",
  tools: "Werkzeuge werden ausgeführt …",
  tool_review: "Auto-Approver prüft den Werkzeugaufruf …",
  running_code: "Code wird ausgeführt …",
  installing_python_packages: "Python-Umgebung wird eingerichtet …",
  web_search: "Websuche läuft …",
  web_read: "Webseite wird gelesen …",
  reading_shares: "Dateifreigaben werden aufgelistet …",
  searching_shares: "Dateifreigabe wird durchsucht …",
  searching_knowledge: "Wissensbasis wird durchsucht …",
  reading_file: "Datei wird gelesen …",
  delivering_file: "Datei wird bereitgestellt …",
  humanizing_text: "Text wird umformuliert …",
  retrying_model: "Modellverbindung unterbrochen, neuer Versuch …",
  waiting_question: "Eine notwendige Antwort steht noch aus …",
};

export function LiveAssistantResponse({
  agentId,
  messages,
  working,
  phase,
  repositoryStep,
  repositoryPercent,
  repositoryDetail,
}: {
  agentId: string;
  messages: Message[];
  working: boolean;
  phase?: string;
  repositoryStep?: string;
  repositoryPercent?: number;
  repositoryDetail?: string;
}) {
  const api = useAPI();
  const { t, locale } = useI18n();
  const source = useMemo(
    () => ({
      subscribe: (listener: () => void) =>
        api.responses.subscribe(agentId, listener),
      snapshot: () => api.responses.get(agentId),
    }),
    [api, agentId],
  );
  const current = useSyncExternalStore(source.subscribe, source.snapshot);
  // Defer the whole frame so an older text cannot acquire a newer draft's ID.
  const deferred = useDeferredValue(current);
  // Never defer removal of provisional text after a failed verification.
  const response = current?.preview || deferred?.preview ? current : deferred;
  const text = response?.text ?? "";
  const persisted =
    response && messages.some((message) => message.id === response.id);

  useEffect(() => {
    if (persisted && response) api.responses.acknowledge(agentId, response.id);
  }, [api, agentId, persisted, response]);

  const generating = response?.status === "running";
  const phaseLabel = phaseLabels[phase ?? ""];
  const tool = phase && knownToolLabel(phase);
  const label = phaseLabel
    ? t(phaseLabel)
    : tool
      ? `${t(tool)} …`
      : t(
          phase === "model" || generating
            ? generating && text
              ? "Schreibt …"
              : "Antwort wird vorbereitet …"
            : "Arbeitet …",
        );
  const step = phase === "repository" ? repositoryStep : undefined;
  const percentage =
    step && repositoryPercent !== undefined && repositoryPercent >= 0
      ? new Intl.NumberFormat(locale, { style: "percent" }).format(
          repositoryPercent / 100,
        )
      : undefined;
  const statusLabel = [
    percentage ? `${label} (${percentage})` : label,
    step && t(step),
    step && repositoryDetail,
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <>
      {!persisted && response && text && (
        <article
          aria-label={t("Live-Antwort")}
          aria-live="off"
          aria-busy={generating}
          className="min-w-0 py-5"
        >
          {response.preview ? (
            <>
              <p className="mb-2 text-xs text-muted">
                {t("Live-Vorschau · Abschlussprüfung ausstehend")}
              </p>
              <div className="whitespace-pre-wrap break-words">{text}</div>
            </>
          ) : (
            <MessageMarkdown content={text} renderMath />
          )}
          {["failed", "interrupted"].includes(response.status) && (
            <p className="mt-2 text-xs text-muted">
              {t("Antwort unterbrochen")}
            </p>
          )}
        </article>
      )}
      <ReasoningPreview
        key={agentId}
        agentId={agentId}
        active={working && (!phase || phase === "model")}
      />
      {working && <WorkingIndicator label={statusLabel} />}
    </>
  );
}
