import { Link } from "@heroui/react";
import { useRef, useState, type ReactNode } from "react";

import { ActionsMenu, type MenuAction } from "./actions-menu";
import { AgentSSHDialog } from "./agent-ssh";
import { useAPI } from "./api";
import { AgentSwitcher } from "./agent-switcher";
import { ChatHeader } from "./chat-header";
import { ConversationModelDialog } from "./conversation-models";
import type { Agent, Project } from "./generated";
import { editorLaunchHref } from "./navigation";
import { useI18n } from "./preferences";
import { RepositoryConnection } from "./repository-connection";
import { TerminalDialog } from "./terminal-launcher";
import { Inspect, type useAction } from "./ui";

export function AgentControls({
  current,
  project,
  onProjectDialog,
  agents,
  onSelect,
  action,
  focusAgentSwitcher,
  onAgentSwitcherFocus,
  actions,
  onStop,
  onOpenTerminal,
  terminalOpen,
  branchSwitcher,
  children,
}: {
  current?: Agent;
  project: Project;
  onProjectDialog: (view: string) => void;
  agents: Agent[];
  onSelect: (id: string) => void;
  action: ReturnType<typeof useAction>;
  focusAgentSwitcher: boolean;
  onAgentSwitcherFocus: () => void;
  actions: MenuAction[];
  onStop?: () => void;
  onOpenTerminal: (open: boolean) => void;
  terminalOpen: boolean;
  branchSwitcher?: ReactNode;
  children?: ReactNode;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const projectActions = useRef<HTMLButtonElement>(null);
  const [dialog, setDialog] = useState<
    "workspace" | "models" | "git" | "ssh" | null
  >(null);
  const workspaceAgentId =
    current?.role === "approver" ? current.parentId : current?.id;
  const hasRepository = Boolean(
    project.repositorySshUrl || project.repositoryId,
  );
  const menu: MenuAction[] = [
    ...actions,
    {
      id: "workspace",
      label: t("Arbeitsbereich"),
      onAction: () => setDialog("workspace"),
    },
    {
      id: "sources",
      label: t("Quellen verwalten"),
      onAction: () => onProjectDialog("sources"),
    },
  ];
  if (current)
    menu.push({
      id: "models",
      label: t("Modelle ändern"),
      onAction: () => setDialog("models"),
    });
  if (workspaceAgentId && hasRepository)
    menu.push({
      id: "git",
      label: t("Git-Verbindung prüfen"),
      onAction: () => setDialog("git"),
    });
  if (current && current.role !== "approver")
    menu.push({
      id: "ssh",
      label: t("SSH-Zugriff"),
      onAction: () => setDialog("ssh"),
    });
  menu.push(
    {
      id: "move",
      label: t("Projekt umziehen"),
      onAction: () => onProjectDialog("move"),
    },
    {
      id: "reset-vm",
      label: t("Projekt-VM zurücksetzen"),
      destructive: true,
      onAction: () =>
        void action.run(() =>
          api.mutate(
            "mutation($projectId:String!){resetProjectVM(projectId:$projectId)}",
            { projectId: project.id },
          ),
        ),
    },
  );
  if (current && current.role !== "approver")
    menu.push({
      id: "delete",
      label: t("Agent entfernen"),
      destructive: true,
      onAction: () =>
        void action.run(async () => {
          await api.removeAgent(current.id);
          onSelect("");
        }),
    });

  return (
    <>
      <ChatHeader
        status={current?.status}
        onStop={onStop}
        busy={action.busy}
        title={
          current ? (
            <AgentSwitcher
              current={current}
              agents={agents}
              onSelect={onSelect}
              autoFocus={focusAgentSwitcher}
              onFocus={onAgentSwitcherFocus}
            />
          ) : (
            project.name
          )
        }
      >
        {children}
        <ActionsMenu
          triggerRef={projectActions}
          label={t("Projektaktionen")}
          actions={menu}
          isDisabled={action.busy}
        />
      </ChatHeader>
      {dialog === "workspace" && (
        <Inspect title={t("Arbeitsbereich")} onClose={() => setDialog(null)}>
          <div className="flex flex-wrap items-center gap-3">
            {branchSwitcher}
            <Link
              href={editorLaunchHref(project.id, workspaceAgentId)}
              target="_blank"
              rel="noopener noreferrer"
              className="min-h-11"
            >
              {t("VS Code in neuem Tab öffnen ↗")}
            </Link>
            <button
              type="button"
              className="min-h-11 text-accent underline"
              onClick={() => {
                setDialog(null);
                onOpenTerminal(true);
              }}
            >
              {t("Terminal in der VM öffnen")}
            </button>
          </div>
        </Inspect>
      )}
      {terminalOpen && (
        <TerminalDialog
          projectId={project.id}
          projectName={project.name}
          agentId={workspaceAgentId}
          hasRepository={hasRepository}
          onClose={() => {
            onOpenTerminal(false);
            requestAnimationFrame(() => projectActions.current?.focus());
          }}
        />
      )}
      {dialog === "models" && current && (
        <ConversationModelDialog
          agentId={current.id}
          projectId={project.id}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog === "git" && workspaceAgentId && (
        <RepositoryConnection
          agentId={workspaceAgentId}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog === "ssh" && current && (
        <AgentSSHDialog
          key={current.id}
          agentId={current.id}
          onClose={() => setDialog(null)}
        />
      )}
    </>
  );
}
