import {
  Button,
  Card,
  Chip,
  Label,
  Input,
  TextField,
  Link,
} from "@heroui/react";
import { useEffect, useRef, useState } from "react";

import { ActionsMenu } from "./actions-menu";
import { useAPI, useQuery } from "./api";
import { ResourceList, useResourcePage } from "./resource-page";
import { newResourceId } from "./resource-id";
import { useBatch } from "./batches";
import type { Project, Source } from "./generated";
import { setRouteParameter, useRoute } from "./navigation";
import { useI18n } from "./preferences";
import { Empty, Failure, Inspect, Loading, Title, useAction } from "./ui";
import { Workspace } from "./workspace";
import { AgentView } from "./agent-view";
import { ChatHeader } from "./chat-header";
import {
  conversationQuery,
  type ConversationSnapshot,
  bootstrapTranscript,
} from "./conversation-bootstrap";
import { SidebarToggle } from "./shell";
import { RemoteEditor } from "./remote-editor";
import { Icon } from "./icons";
import { useSessionUser } from "./session";
import { RustDialog } from "./rust-dialog";
import {
  ProjectOperationBoundary,
  projectOperationFields,
} from "./project-operation";

type ProjectConfigData = {
  projects: Project[];
  executionTargets: { id: string; name: string; kind: string }[];
};

const PROJECT_CONFIG = `query {
  projects(limit:500){id name ownerId emoji archived archivePending directory managedWorkspace machineIds poolIds commitName commitEmail gitConnectionId repositoryId repositoryName repositorySshUrl repositorySshKeyId repositoryCheckoutPaths ${projectOperationFields}}
  executionTargets{id name kind}
}`;

export function Projects() {
  const { t } = useI18n();
  const user = useSessionUser();
  const resource = useResourcePage<ProjectConfigData>(PROJECT_CONFIG);
  const data = resource.data;
  const [editing, setEditing] = useState<Project | null>(null);
  const [moving, setMoving] = useState<Project | null>(null);
  const [archiving, setArchiving] = useState<Project | null>(null);
  const [search, setSearch] = useState("");
  const needle = search.trim().toLocaleLowerCase();
  const projects = useBatch(
    (data?.projects ?? []).filter((project) =>
      `${project.name} ${project.directory}`
        .toLocaleLowerCase()
        .includes(needle),
    ),
    needle,
  );
  return (
    <>
      <Title
        description={t("Wähle ein Projekt und setze eine Unterhaltung fort.")}
      >
        {t("Projekte")}
      </Title>
      <Failure message={resource.error} onRetry={resource.retry} />
      <TextField
        className="mb-5 max-w-sm gap-2"
        value={search}
        onChange={setSearch}
      >
        <Label>{t("Projekte suchen")}</Label>
        <Input
          type="search"
          placeholder={t("Name oder Verzeichnis")}
          className="min-h-11"
        />
      </TextField>
      <ResourceList
        resource={resource}
        batch={projects}
        empty={
          data?.projects.length
            ? t("Keine passenden Projekte")
            : t("Noch keine Projekte")
        }
        className="divide-y divide-separator"
      >
        {(project) => (
          <section
            key={project.id}
            className={`flex min-w-0 items-center gap-1 py-1 ${project.operation?.active ? "opacity-60 grayscale" : ""}`}
          >
            <Link
              href={`#/projects/${encodeURIComponent(project.id)}`}
              aria-label={project.name}
              className="group min-h-20 min-w-0 flex-1 gap-3 rounded-xl px-3 py-4 text-foreground no-underline hover:bg-surface-secondary sm:gap-4"
            >
              <span className="hidden size-10 shrink-0 items-center justify-center text-muted sm:flex">
                {project.emoji ? (
                  <span className="font-emoji text-xl" aria-hidden="true">
                    {project.emoji}
                  </span>
                ) : (
                  <Icon name="projects" className="size-5" />
                )}
              </span>
              <div className="min-w-0 flex-1 space-y-1.5">
                <h2 className="break-words font-medium group-hover:underline">
                  {project.name}
                  {project.archived && (
                    <span className="ml-2 text-xs text-muted">
                      {t("Archiviert")}
                    </span>
                  )}
                </h2>
                <p className="text-xs font-mono text-muted break-all leading-5">
                  {project.directory ||
                    t("Arbeitsbereich wird automatisch angelegt")}
                </p>
                <div className="flex flex-wrap gap-2 [&_[data-slot=chip]]:max-w-full [&_[data-slot=chip-label]]:whitespace-normal">
                  {project.machineIds.map((id) => (
                    <Chip key={id} size="sm" variant="soft">
                      {data?.executionTargets.find(
                        (target) =>
                          target.kind === "machine" && target.id === id,
                      )?.name ?? id}
                    </Chip>
                  ))}
                  {project.poolIds.map((id) => (
                    <Chip key={id} size="sm" variant="soft">
                      {data?.executionTargets.find(
                        (target) => target.kind === "pool" && target.id === id,
                      )?.name ?? id}
                    </Chip>
                  ))}
                </div>
              </div>
            </Link>
            {user?.id === (project.ownerId || "initial-admin") &&
              (!project.archived || project.archivePending) &&
              !project.operation?.active && (
                <div className="flex shrink-0 items-center gap-1">
                  <ActionsMenu
                    label={t("Aktionen für {name}", { name: project.name })}
                    isDisabled={resource.isBusy("project", project.id)}
                    actions={
                      project.archivePending
                        ? [
                            {
                              id: "archive",
                              label: t("Aufräumen wiederholen"),
                              onAction: () => setArchiving(project),
                            },
                          ]
                        : [
                            {
                              id: "edit",
                              label: t("Bearbeiten"),
                              onAction: () => setEditing(project),
                            },
                            {
                              id: "move",
                              label: t("Projekt umziehen"),
                              onAction: () => setMoving(project),
                            },
                            {
                              id: "archive",
                              label: t("Archivieren"),
                              destructive: true,
                              onAction: () => setArchiving(project),
                            },
                            {
                              id: "remove",
                              label: t("Entfernen"),
                              destructive: true,
                              onAction: () =>
                                void resource.remove("project", project.id),
                            },
                          ]
                    }
                  />
                </div>
              )}
          </section>
        )}
      </ResourceList>
      {archiving && (
        <RustDialog
          mode="archive"
          value={archiving}
          onClose={() => setArchiving(null)}
        />
      )}
      {moving && (
        <RustDialog
          mode="move"
          value={
            data?.projects.find((project) => project.id === moving.id) ?? moving
          }
          onClose={() => setMoving(null)}
        />
      )}
      {editing && (
        <RustDialog
          mode="workspace"
          value={{
            project: editing,
            title: t("Projekt bearbeiten"),
            keys: user?.id === "initial-admin",
          }}
          onClose={() => setEditing(null)}
        />
      )}
    </>
  );
}

export function ConversationView({
  legacy,
  agentId,
}: {
  legacy: string;
  agentId: string;
}) {
  const { t } = useI18n();
  const user = useSessionUser();
  const { params } = useRoute();
  // This survives Workspace's temporary unmount while the next bootstrap loads.
  const [focusAgentId, setFocusAgentId] = useState("");
  const {
    data: result,
    error,
    retry,
    loading,
  } = useQuery<{ conversation: ConversationSnapshot }>(conversationQuery, {
    projectId: legacy,
    agentId,
  });
  const data = result?.conversation;
  const project = data?.workspace;
  const projectId = project?.id ?? legacy;
  const operation = project?.operation;
  const blocked = Boolean(operation?.active);
  const deleting = useRef(false);
  const lastTranscript = useRef<ConversationSnapshot | undefined>(undefined);
  if (data?.agent) lastTranscript.current = data;
  if (blocked && operation?.kind === "delete") deleting.current = true;
  const workspace =
    blocked &&
    operation?.kind === "delete" &&
    !data?.agent &&
    lastTranscript.current?.workspace?.id === projectId
      ? lastTranscript.current
      : data;
  const projectDialog = params.get("view") ?? "";
  const setProjectDialog = (value: string) => setRouteParameter("view", value);
  useEffect(() => {
    if (blocked && projectDialog) setRouteParameter("view", "");
  }, [blocked, projectDialog]);
  useEffect(() => {
    if (error === "project not found or not available" && deleting.current)
      location.hash = "#/projects";
  }, [error]);
  if (!project || !data) {
    const transcript = data && bootstrapTranscript(data);
    if (data && transcript && (!agentId || transcript.agent.id === agentId)) {
      return (
        <>
          <Failure message={error} onRetry={retry} />
          <AgentView
            key={transcript.agent.id}
            data={transcript}
            readOnly={
              data.archived || !["owner", "editor"].includes(data.permission)
            }
          />
        </>
      );
    }
    return (
      <section>
        {legacy ? (
          <SidebarToggle />
        ) : (
          <ChatHeader
            title={
              <h1 className="text-lg font-medium">{t("Regulärer Chat")}</h1>
            }
          />
        )}
        {loading ? (
          <Loading />
        ) : (
          <Failure
            message={error || t("Projekt nicht gefunden")}
            onRetry={retry}
          />
        )}
      </section>
    );
  }

  const editorAgentId =
    data.agent?.role === "approver" ? data.agent.parentId : data.agent?.id;
  const owner = user?.id === (project.ownerId || "initial-admin");
  const readOnly = project.permission === "reader";
  return (
    <ProjectOperationBoundary
      projectId={projectId}
      operation={operation}
      owner={owner}
    >
      <Failure message={error} onRetry={retry} />
      {project.archived && (
        <>
          <SidebarToggle />
          <Title
            description={t("Archiviertes Projekt · Verlauf schreibgeschützt")}
          >
            {project.name}
          </Title>
          {!blocked &&
            owner &&
            project.archivePending &&
            (projectDialog === "archive" ? (
              <RustDialog
                mode="archive"
                value={project}
                onClose={() => setProjectDialog("")}
              />
            ) : (
              <Button onPress={() => setProjectDialog("archive")}>
                {t("Aufräumen wiederholen")}
              </Button>
            ))}
        </>
      )}
      <Workspace
        project={project}
        bootstrap={workspace ?? data}
        onProjectDialog={setProjectDialog}
        focusAgentId={focusAgentId}
        onFocusAgent={setFocusAgentId}
        readOnly={readOnly || blocked || project.archived}
      />
      {!project.archived && (
        <>
          {!blocked && projectDialog === "move" && owner && (
            <RustDialog
              mode="move"
              value={project}
              onClose={() => setProjectDialog("")}
            />
          )}
          {!blocked && projectDialog === "settings" && owner && (
            <RustDialog
              mode="workspace"
              value={{
                project,
                title: t("Projekteinstellungen"),
                keys: user?.id === "initial-admin",
              }}
              onClose={() => setProjectDialog("")}
            />
          )}
          {!blocked && projectDialog === "sources" && !readOnly && (
            <Inspect
              title={t("Quellen verwalten")}
              onClose={() => setProjectDialog("")}
            >
              <Sources projectId={projectId} />
            </Inspect>
          )}
          {!blocked && projectDialog === "editor" && !readOnly && (
            <Inspect
              title={t("Editorverbindung")}
              onClose={() => setProjectDialog("")}
            >
              <RemoteEditor project={project} agentId={editorAgentId} />
            </Inspect>
          )}
        </>
      )}
    </ProjectOperationBoundary>
  );
}

function Sources({ projectId }: { projectId: string }) {
  const { t } = useI18n();

  const api = useAPI();
  const { data, error, loading } = useQuery<{
    sources: Source[];
    sshKeys: {
      id: number;
      name: string | null;
      purpose: string;
      purposeId: string;
      canDelete: boolean;
    }[];
  }>(
    `query($id:String!){sources(projectId:$id,limit:500){id projectId name url keyId readOnly bindingId repositoryName projectRoot} sshKeys{id name purpose purposeId canDelete}}`,
    { id: projectId },
  );
  const [editing, setEditing] = useState<Record<string, unknown> | null>(null);
  const [repositoryDialog, setRepositoryDialog] = useState(false);
  const action = useAction();
  if (loading) {
    return <Loading />;
  }

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap gap-2">
        <Button className="min-h-11" onPress={() => setRepositoryDialog(true)}>
          {t("Repository verbinden")}
        </Button>
        <Button
          variant="ghost"
          className="min-h-11"
          onPress={() =>
            setEditing({ id: newResourceId(), projectId, readOnly: false })
          }
        >
          {t("Quelle manuell hinzufügen")}
        </Button>
      </div>
      <Failure message={error || action.error} onRetry={() => api.refresh()} />
      {!data && error ? null : !data?.sources.length ? (
        <Empty>{t("Keine Quellen")}</Empty>
      ) : (
        data.sources.map((source) => (
          <Card key={source.id} variant="secondary">
            <Card.Content className="flex-row flex-wrap items-center justify-between gap-4">
              <div className="min-w-0 flex-1 basis-64">
                <h2 className="font-medium">{source.name}</h2>
                <p className="text-sm text-muted mt-1 break-all">
                  {source.url}
                </p>
                {source.readOnly && (
                  <Chip size="sm" variant="soft" className="mt-3">
                    {t("Nur lesend")}
                  </Chip>
                )}
              </div>
              <ActionsMenu
                label={t("Aktionen für {name}", { name: source.name })}
                isDisabled={action.busy}
                actions={[
                  {
                    id: "edit",
                    label: t("Bearbeiten"),
                    onAction: () => setEditing({ ...source }),
                  },
                  {
                    id: "remove",
                    label: t("Entfernen"),
                    destructive: true,
                    onAction: () =>
                      action.run(() =>
                        api.mutate(
                          "mutation($kind:String!,$id:String!){deleteResource(kind:$kind,id:$id)}",
                          { kind: "source", id: source.id },
                        ),
                      ),
                  },
                ]}
              />
            </Card.Content>
          </Card>
        ))
      )}
      {repositoryDialog && (
        <RustDialog
          mode="connect-source"
          value={{ projectId }}
          onClose={() => setRepositoryDialog(false)}
        />
      )}
      {editing && (
        <RustDialog
          mode="source"
          value={{ input: editing, sshKeys: data?.sshKeys ?? [] }}
          onClose={() => setEditing(null)}
        />
      )}
    </div>
  );
}
