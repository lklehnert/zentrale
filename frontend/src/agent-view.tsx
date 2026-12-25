import { Button } from "@heroui/react";
import { useCallback, useEffect, useState } from "react";

import { useAPI, useQuery } from "./api";
import type { MenuAction } from "./actions-menu";
import { AgentQuestion } from "./agent-question";
import { ModelResponse } from "./model-response";
import { ActivityOutput } from "./activity-details";
import { shortChatTranscriptQuery, type Transcript } from "./agent-transcript";
import type { Agent, Project } from "./generated";
import { useMemo } from "react";
import { useTranscriptHistory } from "./transcript-history";
import { HostKeyTrust } from "./ssh-trust";
import { useI18n } from "./preferences";
import { Failure, Inspect, Loading, useAction } from "./ui";
import { JobsPanel } from "./jobs-panel";
import { TerminalDialog } from "./terminal-launcher";
import { AgentControls } from "./agent-controls";
import { ConversationFiles, WorkspaceFiles } from "./workspace-files";
import { AgentConversation } from "./agent-conversation";
import { RustDialog } from "./rust-dialog";
import { ApproverLog } from "./approver-log";
import { useTranscriptViewport } from "./transcript-viewport";
import { useRoute } from "./navigation";
import { LiveAssistantResponse } from "./live-assistant-response";
import { AgentComposer } from "./agent-composer";
import { useStableValue } from "./stable-data";
import { AgentGoal } from "./agent-goal";
import { goalStatusLabels } from "./goal-format";
import { Icon } from "./icons";
import { loadRust } from "./rust";
import {
  BranchableMessage,
  BranchSwitcher,
  useConversationBranches,
} from "./conversation-branches";
import { parseJSON } from "./agent-activity";
import { record } from "./agent-activity";
import { ActionsMenu } from "./actions-menu";
import { ChatPage, ChatTranscript } from "./chat-layout";
import { ChatHeader } from "./chat-header";
import { ContextDetails } from "./context-window";
import {
  FullscreenDialogAction,
  fullscreenActionClass,
} from "./fullscreen-dialog";
import { usePaletteCommands, type PaletteCommand } from "./command-palette";
import { jumpToTaskItem, TaskRecap } from "./task-recap";
import { useSessionUser } from "./session";
import { TaskSources } from "./task-sources";

const goalStatusColors: Record<string, string> = {
  active: "text-accent",
  reviewing: "text-violet-700 dark:text-violet-300",
  paused: "text-amber-700 dark:text-amber-300",
  blocked: "text-danger",
  budgetLimited: "text-orange-700 dark:text-orange-300",
  usageLimited: "text-orange-700 dark:text-orange-300",
  complete: "text-green-700 dark:text-green-300",
};

export function AgentView({
  agentId,
  project,
  onProjectDialog,
  agents,
  onSelect,
  focusAgentSwitcher,
  onAgentSwitcherFocus,
  initialTranscript,
  managedTranscript = false,
  readOnly = false,
}: {
  agentId: string;
  project?: Project;
  onProjectDialog?: (view: string) => void;
  agents?: Agent[];
  onSelect?: (id: string) => void;
  focusAgentSwitcher?: boolean;
  onAgentSwitcherFocus?: () => void;
  initialTranscript?: Transcript;
  managedTranscript?: boolean;
  readOnly?: boolean;
}) {
  const { t, locale, theme, showDiagnostics } = useI18n();

  const api = useAPI();
  const user = useSessionUser();
  const [terminalOpen, setTerminalOpen] = useState(false);
  const [chatDialog, setChatDialog] = useState<
    "recap" | "models" | "context" | "branches" | "share" | "agent-ssh" | null
  >(null);
  const [review, setReview] = useState(false);
  const [recapJobId, setRecapJobId] = useState("");
  const { params } = useRoute();
  const { data, error, loading } = useQuery<Transcript>(
    shortChatTranscriptQuery,
    {
      id: agentId,
    },
    { enabled: !managedTranscript, initialData: initialTranscript },
  );
  const [inspection, setInspection] = useState<{
    title: string;
    content: string;
    kind?: "model";
  } | null>(null);
  const action = useAction();
  const exportAction = useAction();
  const exportHTML = () => {
    void exportAction.run(
      async () => {
        try {
          const rust = await loadRust();
          await rust.download_transcript(
            agentId,
            locale,
            theme,
            showDiagnostics,
          );
        } catch {
          throw new Error("HTML-Export fehlgeschlagen.");
        }
      },
      "export",
      { announce: false },
    );
  };
  const connectionChallenge = data?.agentRunState?.hostKey.publicKey
    ? data.agentRunState.hostKey
    : undefined;
  const current = useStableValue(
    data?.agent ?? agents?.find((agent) => agent.id === agentId),
  );
  const conversationActions: MenuAction[] = [];
  const stop =
    !readOnly && current?.role === "main" && current.status === "running"
      ? () =>
          void action.run(() =>
            api.mutate(
              "mutation($agentId:String!){stopAgent(agentId:$agentId)}",
              { agentId },
              { announce: false },
            ),
          )
      : undefined;
  if (current) {
    conversationActions.push({
      id: "export-html",
      label: t("Als HTML exportieren"),
      onAction: exportHTML,
    });
  }
  if (project?.permission === "owner" && !readOnly && current?.role === "main")
    conversationActions.push({
      id: "share",
      label: t("Unterhaltung teilen"),
      onAction: () => setChatDialog("share"),
    });
  const branches = useConversationBranches(agentId, current?.role === "main");
  const branchSwitcher = (
    <BranchSwitcher
      branches={branches}
      current={agentId}
      projectId={project?.id ?? ""}
    />
  );
  const agentError = current?.error;
  const policyBlocked =
    current?.status === "error" &&
    (data?.agentRunState?.phase === "cyber_policy" ||
      /^provider did not complete the response \(cyber_policy[;)]/.test(
        agentError ?? "",
      ));
  const agentFailure = policyBlocked
    ? agentError ||
      data?.agentRunState?.error ||
      "Der Anbieter hat die Modellanfrage abgelehnt."
    : agentError !== data?.goal?.reason &&
        agentError !== "service shut down" &&
        agentError !== "service restarted"
      ? agentError
      : undefined;
  const canContinue =
    current?.role === "main" &&
    ((current.status === "interrupted" && !agentFailure) ||
      (current.status === "stopped" && Boolean(data?.agentInputs?.length)));
  const inputs = useStableValue(data?.agentInputs ?? []);
  const viewport = useTranscriptViewport(
    Boolean(inspection || review || recapJobId),
    Boolean(data),
  );
  const incoming = useMemo(
    () =>
      data ? [...data.messages, ...(data.recentMessages ?? [])] : undefined,
    [data],
  );
  const history = useTranscriptHistory(agentId, incoming, viewport.following);
  const visibleMessages = history.messages;
  const questionId =
    current?.role === "main"
      ? data?.questions.find((question) => question.status === "open")?.id
      : undefined;
  const canReview = Boolean(current && current.role !== "approver");
  const goal = data?.goal;
  const codexGoal = goal?.id.startsWith("codex-goal:") ? goal : null;
  const reviewingGoal = data?.agentRunState?.phase === "goal_review";
  const goalStatus = codexGoal
    ? reviewingGoal && codexGoal.status === "active"
      ? "reviewing"
      : codexGoal.status
    : "";
  const goalLabel = goalStatus
    ? t(goalStatusLabels[goalStatus] ?? goalStatus)
    : t("Kein Codex-Ziel");
  const goalShortcutLabel = `${t("Zielstatus")} · ${goalLabel}`;
  const goalShortcut = project && data && current?.role === "main" && (
    <Button
      isIconOnly
      variant="ghost"
      className={fullscreenActionClass}
      aria-label={goalShortcutLabel}
      render={(props) => <button {...props} title={goalShortcutLabel} />}
      onPress={() => setChatDialog("recap")}
    >
      <Icon
        name="goal"
        className={`size-4 ${goalStatusColors[goalStatus] ?? "text-muted"}`}
      />
    </Button>
  );
  const reviewShortcut = canReview ? (
    <FullscreenDialogAction
      icon="git"
      label={t("Änderungen")}
      onPress={() => setReview(true)}
    />
  ) : null;
  if (canReview)
    conversationActions.push({
      id: "changes",
      label: t("Änderungen"),
      onAction: () => setReview(true),
    });
  if (current)
    conversationActions.push({
      id: "context",
      label: t("Kontextfenster"),
      onAction: () => setChatDialog("context"),
    });
  if (
    project &&
    data &&
    (current?.role === "main" || (current?.role === "subagent" && data.goal))
  ) {
    conversationActions.unshift({
      id: "recap",
      label: t("Aktueller Stand"),
      onAction: () => setChatDialog("recap"),
    });
  }
  if (!project && current) {
    if (current.role === "main")
      conversationActions.push({
        id: "agent-ssh",
        label: t("SSH-Zugriff"),
        onAction: () => setChatDialog("agent-ssh"),
      });
    if (!readOnly)
      conversationActions.unshift({
        id: "models",
        label: t("Modelle ändern"),
        onAction: () => setChatDialog("models"),
      });
    conversationActions.push({
      id: "branches",
      label: t("Unterhaltungszweige"),
      onAction: () => setChatDialog("branches"),
    });
  }
  const commands = useMemo(() => {
    const entries: PaletteCommand[] = [];
    if (canReview)
      entries.push({
        id: "changes",
        label: t("Änderungen"),
        icon: "git",
        run: () => setReview(true),
      });
    if (questionId)
      entries.push({
        id: "question",
        label: t("Offene Rückfrage"),
        icon: "chat",
        run: () => jumpToTaskItem(`task-question-${questionId}`),
      });
    if (!readOnly && (project ? onProjectDialog : current?.role === "main"))
      entries.push({
        id: "terminal",
        label: t("Terminal in der VM öffnen"),
        icon: "terminal",
        run: () => setTerminalOpen(true),
      });
    return entries;
  }, [
    canReview,
    questionId,
    project?.id,
    Boolean(onProjectDialog),
    current?.role,
    readOnly,
    t,
  ]);
  usePaletteCommands(commands);
  const recapJob = data?.jobs.find((job) => job.id === recapJobId);

  useEffect(() => {
    if (!data) {
      return;
    }
    api.inputs.acknowledge(
      new Set([
        ...(data.agentInputs ?? []).map((input) => input.id),
        ...data.messages.map((message) => message.id),
        ...(data.recentMessages ?? []).map((message) => message.id),
      ]),
    );
  }, [api, data]);

  const detailsTitle = t("Schrittdetails");
  const inspectModel = useCallback(
    (content: string) =>
      setInspection({ title: detailsTitle, content, kind: "model" }),
    [detailsTitle],
  );
  const resume = () =>
    action.run(
      () =>
        api.mutate(
          "mutation($agentId:String!){resumeInputs(agentId:$agentId)}",
          { agentId },
          { announce: false },
        ),
      "default",
      { announce: false },
    );
  let retryFailure: (() => void) | undefined;
  if (error) {
    retryFailure = () => api.refresh();
  } else if (agentFailure && !readOnly && current?.role !== "approver") {
    if (!policyBlocked) {
      retryFailure = resume;
    } else if (current?.role === "main") {
      retryFailure = () =>
        viewport.composer.current?.querySelector("textarea")?.focus();
    }
  }
  const inspectionDialog = inspection && (
    <Inspect title={inspection.title} onClose={() => setInspection(null)}>
      {inspection.kind === "model" ? (
        <ModelResponse content={inspection.content} />
      ) : (
        <ActivityOutput content={inspection.content} />
      )}
    </Inspect>
  );

  const view = (
    <ChatPage ref={viewport.root} aria-label={current?.name || t("Agent")}>
      {project &&
      onProjectDialog &&
      agents &&
      onSelect &&
      onAgentSwitcherFocus ? (
        <AgentControls
          project={project}
          onProjectDialog={onProjectDialog}
          focusAgentSwitcher={Boolean(focusAgentSwitcher)}
          onAgentSwitcherFocus={onAgentSwitcherFocus}
          actions={conversationActions}
          onStop={stop}
          terminalOpen={terminalOpen}
          onOpenTerminal={setTerminalOpen}
          branchSwitcher={branchSwitcher}
          current={current}
          agents={agents}
          onSelect={onSelect}
          action={action}
        >
          {goalShortcut}
          {reviewShortcut}
        </AgentControls>
      ) : (
        <ChatHeader
          status={current?.status}
          onStop={stop}
          busy={action.busy}
          title={
            <h1 className="truncate text-lg font-medium">
              {current?.name || t("Kurzchat")}
            </h1>
          }
        >
          {goalShortcut}
          {reviewShortcut}
          {conversationActions.length > 0 && (
            <ActionsMenu
              label={t("Unterhaltungsaktionen")}
              actions={conversationActions}
              isDisabled={exportAction.busy}
            />
          )}
        </ChatHeader>
      )}
      {terminalOpen && !project && current && !readOnly && (
        <TerminalDialog
          projectId=""
          projectName={current.name}
          agentId={current.id}
          hasRepository={false}
          onClose={() => setTerminalOpen(false)}
        />
      )}
      {chatDialog === "agent-ssh" && (
        <RustDialog
          mode="agent-ssh"
          value={{ agentId }}
          onClose={() => setChatDialog(null)}
        />
      )}
      {(chatDialog === "models" || chatDialog === "share") && (
        <RustDialog
          mode={chatDialog === "share" ? "share" : "conversation"}
          value={{ agentId }}
          onClose={() => setChatDialog(null)}
        />
      )}
      {chatDialog === "branches" && (
        <Inspect
          title={t("Unterhaltungszweige")}
          onClose={() => setChatDialog(null)}
        >
          {branchSwitcher}
        </Inspect>
      )}
      {chatDialog === "context" && current && (
        <Inspect
          title={t("Kontextfenster")}
          onClose={() => setChatDialog(null)}
        >
          <ContextDetails
            agentId={current.id}
            tokens={current.contextTokens}
            limit={current.contextWindow}
          />
        </Inspect>
      )}
      {current?.contextWindow &&
      (current.contextTokens ?? 0) >= 0.9 * current.contextWindow ? (
        <p
          role="status"
          className="mx-auto mt-2 max-w-[96rem] text-sm text-muted"
        >
          <button
            type="button"
            className="min-h-11 underline"
            onClick={() => setChatDialog("context")}
          >
            {t("Kontextfenster fast voll")}
          </button>
        </p>
      ) : null}
      <Failure message={exportAction.error} />
      {project && current?.taskSources?.length ? (
        <div className="mx-auto mt-3 max-w-[96rem] space-y-2">
          <TaskSources sources={current.taskSources} />
        </div>
      ) : null}
      {project &&
        data &&
        (current?.role === "main" ||
          (current?.role === "subagent" && data.goal)) && (
          <TaskRecap
            key={`${user?.id ?? ""}:${agentId}`}
            open={chatDialog === "recap"}
            onClose={() => setChatDialog(null)}
            data={data}
            messages={visibleMessages}
            userId={user?.id}
            onJob={(id) => {
              setChatDialog(null);
              setRecapJobId(id);
            }}
            goal={
              goal ? (
                <AgentGoal
                  embedded
                  readOnly={readOnly}
                  goal={goal}
                  saved={!codexGoal}
                  working={current.status === "running"}
                  reviewing={reviewingGoal}
                  allowDiscard={current.role === "main"}
                  allowResume={!policyBlocked}
                />
              ) : (
                <p className="mb-4 text-sm text-muted">
                  {t("Noch kein Ziel gesetzt")}
                </p>
              )
            }
          />
        )}
      {canReview && review && (
        <RustDialog
          key={`review:${agentId}`}
          mode="review"
          value={{
            agentId,
            write: !readOnly && Boolean(project),
            comment: !readOnly && current?.role === "main",
          }}
          onClose={(text) => {
            if (text && !readOnly && current?.role === "main")
              api.inputs.submit(agentId, text, "queue");
            setReview(false);
          }}
        />
      )}
      {recapJob && (
        <Inspect
          title={t("Letzter Testlauf")}
          onClose={() => setRecapJobId("")}
        >
          <JobsPanel jobs={[recapJob]} readOnly={readOnly} />
        </Inspect>
      )}
      <ChatTranscript>
        <div ref={history.sentinel} aria-hidden="true" className="h-px" />
        {history.loading && <Loading />}
        <Failure message={history.error} onRetry={history.retry} />
        {loading && !data ? (
          <Loading />
        ) : current?.role === "approver" ? (
          <ApproverLog
            messages={visibleMessages}
            parentId={current.parentId}
            reviewer={current.id}
            working={current.status === "running"}
            onInspect={inspectModel}
          />
        ) : !visibleMessages.length && !error ? (
          <div className="flex min-h-[calc(100dvh-19rem)] flex-col items-center justify-center gap-3 px-3 py-8 text-center">
            <h2 className="text-2xl font-medium tracking-tight">
              {t(
                project
                  ? "Woran möchtest du arbeiten?"
                  : "Was möchtest du wissen?",
              )}
            </h2>
            <p className="max-w-md text-sm leading-7 text-muted">
              {t(
                project
                  ? "Beschreibe dein Ziel. Der Agent kümmert sich um die nächsten Schritte."
                  : "Stell eine Frage oder füge eine Datei hinzu.",
              )}
            </p>
          </div>
        ) : (
          <AgentConversation
            messages={visibleMessages}
            projectDirectory={project?.directory}
            projectId={project?.id}
            working={current?.status === "running"}
            onInspect={inspectModel}
            renderUserMessage={
              current?.role === "main"
                ? (message, renderBubble) =>
                    record(parseJSON(message.content)).kind ===
                    "user_question_answer" ? (
                      renderBubble()
                    ) : (
                      <BranchableMessage
                        message={message}
                        branches={branches}
                        projectId={project?.id ?? ""}
                        disabled={readOnly || current.status === "running"}
                        renderBubble={renderBubble}
                      />
                    )
                : undefined
            }
          />
        )}
        {data?.questions
          .filter(
            (question) =>
              question.status === "open" && current?.role === "main",
          )
          .map((question) => (
            <div
              key={question.id}
              id={`task-question-${question.id}`}
              tabIndex={-1}
            >
              <AgentQuestion question={question} readOnly={readOnly} />
            </div>
          ))}
        {data?.jobs.some((job) => job.status === "running") && (
          <section className="my-5 border-t border-border pt-4">
            <h2 className="mb-3 font-mono text-xs text-muted">
              {t("Laufende Jobs")}
            </h2>
            <JobsPanel
              jobs={data.jobs.filter((job) => job.status === "running")}
              readOnly={readOnly}
            />
          </section>
        )}
        {connectionChallenge && !readOnly && (
          <div className="my-4">
            <HostKeyTrust
              challenge={connectionChallenge}
              onTrusted={async () => {
                await resume();
              }}
            />
          </div>
        )}
        <Failure
          message={
            error ||
            (!connectionChallenge && action.error) ||
            agentFailure ||
            undefined
          }
          onRetry={retryFailure}
        />
        {policyBlocked && !readOnly && (
          <p className="my-3 text-sm text-muted">
            {t(
              current?.role === "main"
                ? "Der Arbeitsstand bleibt erhalten. Präzisiere in einer neuen Nachricht das Ziel und den zulässigen Umfang."
                : "Der Arbeitsstand bleibt erhalten. Präzisiere das Ziel und den zulässigen Umfang im Hauptchat.",
            )}
          </p>
        )}
        {canContinue && !readOnly && (
          <Button
            variant="ghost"
            size="sm"
            isPending={action.busy}
            onPress={resume}
          >
            {t("Verarbeitung fortsetzen")}
          </Button>
        )}
        {current?.role !== "approver" && (
          <LiveAssistantResponse
            agentId={agentId}
            messages={visibleMessages}
            working={current?.status === "running"}
            phase={data?.agentRunState?.phase}
            repositoryStep={data?.agentRunState?.repositoryStep}
            repositoryPercent={data?.agentRunState?.repositoryPercent}
            repositoryDetail={data?.agentRunState?.repositoryDetail}
          />
        )}
      </ChatTranscript>
      {!readOnly && current?.role === "main" && (
        <AgentComposer
          key={agentId}
          agentId={agentId}
          inputs={inputs}
          messages={visibleMessages}
          hasOlderMessages={history.hasMore}
          following={viewport.following}
          latest={viewport.latest}
          composerRef={viewport.composer}
          autoFocus={params.get("compose") === "1" && !focusAgentSwitcher}
          shortChat={!project}
        />
      )}
      {(readOnly || current?.role !== "main") && (
        <footer
          ref={viewport.readonlyBar}
          className="fixed right-[var(--side-drawer-width,0px)] bottom-0 left-0 z-20 flex flex-wrap items-center justify-between gap-2 border-t border-border bg-surface px-4 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] text-xs text-muted sm:px-6 lg:left-[var(--sidebar-width,260px)] lg:px-8"
        >
          <p>{t("Dieser Verlauf ist schreibgeschützt.")}</p>
        </footer>
      )}
      {inspectionDialog}
    </ChatPage>
  );
  return (
    <ConversationFiles key={agentId} messages={visibleMessages}>
      {!project && !readOnly && current?.role === "main" ? (
        <WorkspaceFiles projectId="" agentId={agentId} directory="">
          {view}
        </WorkspaceFiles>
      ) : (
        view
      )}
    </ConversationFiles>
  );
}
