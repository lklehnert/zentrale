import { RepositoryPicker, type RepositoryChoice } from "./repository-picker";
import {
  Button,
  Card,
  Chip,
  Label,
  Input,
  TextField,
  TextArea,
  Link,
} from "@heroui/react";
import { useEffect, useRef, useState } from "react";

import { ActionsMenu } from "./actions-menu";
import { useAPI, useQuery } from "./api";
import { ResourceList, useResourcePage } from "./resource-page";
import { newResourceId } from "./resource-id";
import { useBatch } from "./batches";
import type { Config } from "./config";
import type { Project, Source } from "./generated";
import { setRouteParameter, useRoute } from "./navigation";
import { useI18n } from "./preferences";
import type { EditorStep, Field } from "./ui";
import {
  Editor,
  Empty,
  Failure,
  Inspect,
  Loading,
  Title,
  useAction,
} from "./ui";
import { Workspace } from "./workspace";
import {
  conversationBootstrapQuery,
  type ConversationBootstrap,
} from "./conversation-bootstrap";
import { SidebarToggle } from "./shell";
import { RemoteEditor } from "./remote-editor";
import { Icon } from "./icons";
import { useSessionUser } from "./session";
import { WorkspaceDialog } from "./project-sharing";
import {
  ProjectOperationBoundary,
  projectOperationFields,
} from "./project-operation";

type ProjectConfig = Pick<Config, "projects" | "commitIdentity"> & {
  machines: Pick<Config["machines"][number], "id" | "name" | "jumpHostOnly">[];
  pools: Pick<Config["pools"][number], "id" | "name">[];
  sshKeys?: Config["sshKeys"];
};

const PROJECT_CONFIG = `query($keys:Boolean!){
  projects(limit:500){id name ownerId emoji archived archivePending directory managedWorkspace machineIds poolIds commitName commitEmail gitConnectionId repositoryId repositoryName repositorySshUrl repositorySshKeyId repositoryCheckoutPaths ${projectOperationFields}}
  projectTargets{id name kind}
  sshKeys @include(if:$keys){id name fingerprint publicKey purpose purposeId canDelete canRevoke}
  commitIdentity{name email}
}`;

type ProjectConfigData = Omit<ProjectConfig, "machines" | "pools"> & {
  projectTargets: { id: string; name: string; kind: string }[];
};

function projectConfig(
  data: ProjectConfigData | undefined,
): ProjectConfig | undefined {
  if (!data) return undefined;

  return {
    ...data,
    machines: data.projectTargets
      .filter((target) => target.kind === "machine")
      .map((target) => ({ ...target, jumpHostOnly: false })),
    pools: data.projectTargets.filter((target) => target.kind === "pool"),
  };
}

function newProject() {
  return {
    id: newResourceId(),
    name: "",
    managedWorkspace: true,
    machineIds: [],
    poolIds: [],
    executionTarget: "",
  };
}

function projectEditorValue(value: Record<string, unknown>) {
  const machines = (value.machineIds ?? []) as string[];
  const pools = (value.poolIds ?? []) as string[];
  return {
    ...value,
    checkoutPathsText: ((value.repositoryCheckoutPaths ?? []) as string[]).join(
      "\n",
    ),
    executionTarget:
      machines.length + pools.length === 1
        ? machines.length
          ? `machine:${machines[0]}`
          : `pool:${pools[0]}`
        : "",
  };
}

function projectInput(value: Record<string, unknown>) {
  const {
    executionTarget,
    checkoutPathsText,
    ownerId: _owner,
    permission: _permission,
    archived: _archived,
    archivePending: _pending,
    operation: _operation,
    ...input
  } = value;
  const selected = String(executionTarget ?? "");
  return {
    ...input,
    repositoryCheckoutPaths:
      input.repositoryId || input.repositorySshUrl
        ? String(checkoutPathsText ?? "")
            .split("\n")
            .map((line) => line.trim())
            .filter(Boolean)
        : [],
    machineIds: selected.startsWith("machine:") ? [selected.slice(8)] : [],
    poolIds: selected.startsWith("pool:") ? [selected.slice(5)] : [],
  };
}

function ProjectRepository({
  value,
  patch,
  keys,
}: {
  value: Record<string, unknown>;
  patch: (changes: Record<string, unknown>) => void;
  keys?: Config["sshKeys"];
}) {
  const { t } = useI18n();
  return (
    <>
      <RepositoryPicker
        value={value as Partial<RepositoryChoice>}
        onChange={(choice) => patch(choice)}
        ssh={
          keys && {
            keys,
            onChange: (changes) =>
              patch({
                gitConnectionId: "",
                repositoryId: "",
                repositoryName: "",
                ...changes,
              }),
          }
        }
      />
      {!!(value.repositoryId || value.repositorySshUrl) && (
        <TextField
          className="gap-2"
          value={String(value.checkoutPathsText ?? "")}
          onChange={(checkoutPathsText) => patch({ checkoutPathsText })}
        >
          <Label>{t("Checkout-Verzeichnisse (optional)")}</Label>
          <TextArea
            rows={3}
            placeholder={"src\ndocs"}
            aria-describedby="repository-checkout-paths-description"
          />
          <p
            id="repository-checkout-paths-description"
            className="text-xs text-muted"
          >
            {t(
              "Ein Verzeichnis pro Zeile. Beim ersten Checkout werden diese Verzeichnisse und die Dateien auf oberster Ebene angelegt. Leer lassen für einen vollständigen Checkout.",
            )}
          </p>
        </TextField>
      )}
    </>
  );
}

export function Projects() {
  const { t } = useI18n();
  const user = useSessionUser();
  const canCreate = Boolean(user?.role === "admin" || user?.canCreateProjects);
  const resource = useResourcePage<ProjectConfigData>(PROJECT_CONFIG, {
    keys: user?.id === "initial-admin",
  });
  const { api } = resource;
  const data = projectConfig(resource.data);
  const [editing, setEditing] = useState<Record<string, unknown> | null>(null);
  const [moving, setMoving] = useState<Project | null>(null);
  const [sharing, setSharing] = useState<Project | null>(null);
  const [archiving, setArchiving] = useState<Project | null>(null);
  const { params } = useRoute();

  useEffect(() => {
    setEditing(canCreate && params.get("new") === "1" ? newProject() : null);
  }, [params.get("new"), canCreate]);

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
  const existing = data?.projects.some((project) => project.id === editing?.id);
  const canReassign =
    !existing || !projectEditorValue(editing ?? {}).executionTarget;
  const fields = projectFields(data, t).filter(
    (field) => canReassign || field.key !== "executionTarget",
  );
  const create = () => setEditing(newProject());

  return (
    <>
      <Title
        description={t("Wähle ein Projekt und setze eine Unterhaltung fort.")}
        action={
          canCreate && (
            <Button className="min-h-11" onPress={create}>
              <Icon name="plus" />
              {t("Projekt anlegen")}
            </Button>
          )
        }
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
                      {data?.machines.find((machine) => machine.id === id)
                        ?.name ?? id}
                    </Chip>
                  ))}
                  {project.poolIds.map((id) => (
                    <Chip key={id} size="sm" variant="soft">
                      {data?.pools.find((pool) => pool.id === id)?.name ?? id}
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
                              onAction: () => setEditing({ ...project }),
                            },
                            {
                              id: "move",
                              label: t("Projekt umziehen"),
                              onAction: () => setMoving(project),
                            },
                            {
                              id: "share",
                              label: t("Mitglieder"),
                              onAction: () => setSharing(project),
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
      {sharing && (
        <WorkspaceDialog
          mode="share"
          project={sharing}
          onClose={() => setSharing(null)}
        />
      )}
      {archiving && (
        <WorkspaceDialog
          mode="archive"
          project={archiving}
          onClose={() => setArchiving(null)}
        />
      )}
      {moving && (
        <MoveProject
          project={
            data?.projects.find((project) => project.id === moving.id) ?? moving
          }
          onClose={() => setMoving(null)}
        />
      )}
      {editing && (
        <Editor
          placement="top"
          title={
            data?.projects.some((project) => project.id === editing.id)
              ? t("Projekt bearbeiten")
              : t("Neues Projekt")
          }
          fields={fields}
          steps={
            data?.projects.some((project) => project.id === editing.id)
              ? undefined
              : projectCreationSteps(t, data)
          }
          submitLabel={
            data?.projects.some((project) => project.id === editing.id)
              ? undefined
              : t("Projekt anlegen")
          }
          initial={projectEditorValue(editing)}
          renderExtra={(value, patch) => (
            <ProjectRepository
              value={value}
              patch={patch}
              keys={data?.sshKeys}
            />
          )}
          onClose={() => {
            setEditing(null);
            if (params.get("new")) setRouteParameter("new", "");
          }}
          onSave={(input) =>
            api.mutate(
              "mutation($input:ProjectInput!){saveProject(input:$input){id}}",
              { input: projectInput(input) },
            )
          }
        />
      )}
    </>
  );
}

export function ProjectView({ projectId }: { projectId: string }) {
  const { t } = useI18n();
  const api = useAPI();
  const user = useSessionUser();
  const { params } = useRoute();
  // This survives Workspace's temporary unmount while the next bootstrap loads.
  const [focusAgentId, setFocusAgentId] = useState("");
  const {
    data: result,
    error,
    loading,
  } = useQuery<{ conversationBootstrap: ConversationBootstrap }>(
    conversationBootstrapQuery,
    { projectId, agentId: params.get("agent") ?? "" },
  );
  const unavailable = error === "project not found or not available";
  const data = unavailable ? undefined : result?.conversationBootstrap;
  const lastTranscript = useRef<ConversationBootstrap | undefined>(undefined);
  const operation = data?.project.operation;
  const blocked = Boolean(operation?.active);
  if (data?.agent) lastTranscript.current = data;
  const deleting = useRef(false);
  if (blocked && operation?.kind === "delete") deleting.current = true;
  const workspace =
    blocked &&
    operation?.kind === "delete" &&
    !data?.agent &&
    lastTranscript.current?.project.id === projectId
      ? lastTranscript.current
      : data;
  const projectDialog = params.get("view") ?? "";
  const setProjectDialog = (value: string) => setRouteParameter("view", value);
  useEffect(() => {
    if (blocked && projectDialog) setRouteParameter("view", "");
  }, [blocked, projectDialog]);
  useEffect(() => {
    if (unavailable && deleting.current) location.hash = "#/projects";
  }, [unavailable]);
  if (loading) {
    return (
      <>
        <SidebarToggle />
        <Loading />
      </>
    );
  }

  if (!data?.project) {
    return (
      <>
        <SidebarToggle />
        <Failure
          message={error || t("Projekt nicht gefunden")}
          onRetry={() => api.refresh()}
        />
      </>
    );
  }

  const selectedAgent =
    data.agents.find((agent) => agent.id === params.get("agent")) ??
    data.agents.find((agent) => agent.role === "main");
  const editorAgentId =
    selectedAgent?.role === "approver"
      ? selectedAgent.parentId
      : selectedAgent?.id;

  const owner = user?.id === (data.project.ownerId || "initial-admin");
  const readOnly = data.project.permission === "reader";

  if (data.project.archived) {
    return (
      <ProjectOperationBoundary
        projectId={projectId}
        operation={operation}
        owner={owner}
      >
        <SidebarToggle />
        <Title
          description={t("Archiviertes Projekt · Verlauf schreibgeschützt")}
        >
          {data.project.name}
        </Title>
        {!blocked && owner && data.project.archivePending && (
          <Button onPress={() => setProjectDialog("archive")}>
            {t("Aufräumen wiederholen")}
          </Button>
        )}
        {!blocked &&
          owner &&
          data.project.archivePending &&
          projectDialog === "archive" && (
            <WorkspaceDialog
              mode="archive"
              project={data.project}
              onClose={() => setProjectDialog("")}
            />
          )}
        <Workspace
          project={data.project}
          agents={data.agents}
          bootstrap={data}
          onProjectDialog={setProjectDialog}
          focusAgentId={focusAgentId}
          onFocusAgent={setFocusAgentId}
        />
      </ProjectOperationBoundary>
    );
  }

  return (
    <ProjectOperationBoundary
      projectId={projectId}
      operation={operation}
      owner={owner}
    >
      <Failure message={error} onRetry={() => api.refresh()} />
      <Workspace
        project={data.project}
        agents={workspace?.agents ?? data.agents}
        bootstrap={workspace ?? data}
        onProjectDialog={setProjectDialog}
        focusAgentId={focusAgentId}
        onFocusAgent={setFocusAgentId}
        readOnly={readOnly || blocked}
      />
      {!blocked && projectDialog === "move" && owner && (
        <MoveProject
          project={data.project}
          onClose={() => setProjectDialog("")}
        />
      )}
      {!blocked && projectDialog === "settings" && owner && (
        <ProjectSettings
          project={data.project}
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
          <RemoteEditor project={data.project} agentId={editorAgentId} />
        </Inspect>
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
  const [repositoryChoice, setRepositoryChoice] = useState<RepositoryChoice>();
  const action = useAction();
  const fields: Field[] = [
    { key: "name", label: t("Verzeichnisname"), required: true },
    {
      key: "url",
      label: "SSH-URL",
      required: true,
      placeholder: "git@github.com:owner/repository.git",
    },
    {
      key: "keyId",
      label: t("SSH-Schlüssel"),
      type: "select",
      required: true,
      options: data?.sshKeys
        .filter(
          (key) =>
            key.canDelete ||
            (key.purpose === "source" && key.purposeId === editing?.id) ||
            key.id === Number(editing?.keyId),
        )
        .map((key) => ({
          key: String(key.id),
          label: key.name || t("Schlüssel {id}", { id: key.id ?? "" }),
        })),
    },
    { key: "readOnly", label: t("Nur lesend einbinden"), type: "check" },
  ];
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
                    onAction: () =>
                      setEditing({ ...source, keyId: String(source.keyId) }),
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
        <Inspect
          title={t("Repository verbinden")}
          placement="top"
          onClose={() => setRepositoryDialog(false)}
          isBusy={action.busy}
        >
          <div className="space-y-5">
            <RepositoryPicker
              value={repositoryChoice ?? {}}
              onChange={setRepositoryChoice}
            />
            <Failure message={action.error} />
            <div className="flex justify-end gap-2">
              <Button
                variant="ghost"
                className="min-h-11"
                isDisabled={action.busy}
                onPress={() => setRepositoryDialog(false)}
              >
                {t("Abbrechen")}
              </Button>
              <Button
                className="min-h-11"
                isPending={action.busy}
                isDisabled={!repositoryChoice?.repositoryId}
                onPress={() =>
                  action.run(async () => {
                    await api.mutate(
                      "mutation($projectId:String!,$connectionId:String!,$repositoryId:String!){connectRepository(projectId:$projectId,connectionId:$connectionId,repositoryId:$repositoryId){id}}",
                      {
                        projectId,
                        connectionId: repositoryChoice?.gitConnectionId,
                        repositoryId: repositoryChoice?.repositoryId,
                      },
                    );
                    setRepositoryDialog(false);
                    setRepositoryChoice(undefined);
                  })
                }
              >
                {t("Verbinden")}
              </Button>
            </div>
          </div>
        </Inspect>
      )}
      {editing && (
        <Editor
          title={t("Quelle konfigurieren")}
          fields={
            editing.bindingId || editing.projectRoot
              ? fields.filter(
                  (field) => field.key === "name" || field.key === "readOnly",
                )
              : fields
          }
          initial={editing}
          onClose={() => setEditing(null)}
          onSave={(value) =>
            api.mutate(
              "mutation($input:SourceInput!){saveSource(input:$input){id}}",
              { input: { ...value, keyId: Number(value.keyId) } },
            )
          }
        />
      )}
    </div>
  );
}

function projectFields(
  data: ProjectConfig | undefined,
  t: ReturnType<typeof useI18n>["t"],
): Field[] {
  return [
    { key: "name", label: "Name", required: true },
    { key: "emoji", label: t("Projekt-Emoji (optional)"), placeholder: "🪴" },
    {
      key: "executionTarget",
      label: t("Fernmaschine oder Pool"),
      type: "select",
      required: true,
      options: [
        ...(data?.machines ?? [])
          .filter((machine) => !machine.jumpHostOnly)
          .map((machine) => ({
            key: `machine:${machine.id}`,
            label: `${t("Fernmaschine")}: ${machine.name}`,
          })),
        ...(data?.pools ?? []).map((pool) => ({
          key: `pool:${pool.id}`,
          label: `Pool: ${pool.name}`,
        })),
      ],
    },
    {
      key: "commitName",
      label: "Commit-Name (optional)",
      placeholder: data?.commitIdentity?.name,
      description: t(
        "Beide Felder leer lassen, um die persönliche Commit-Identität des Projektbesitzers zu verwenden.",
      ),
    },
    {
      key: "commitEmail",
      label: "Commit-E-Mail (optional)",
      type: "email",
      placeholder: data?.commitIdentity?.email || "dev@example.org",
    },
  ];
}

function projectCreationSteps(
  t: ReturnType<typeof useI18n>["t"],
  data: ProjectConfig | undefined,
): EditorStep[] {
  return [
    {
      id: "project",
      title: t("Wie heißt dein Projekt?"),
      description: t(
        "Der Arbeitsbereich wird automatisch auf der gewählten Maschine oder im Pool angelegt.",
      ),
      fields: ["name", "emoji"],
    },
    {
      id: "machines",
      title: t("Wo sollen die Agenten arbeiten?"),
      description: t("Wähle genau eine Fernmaschine oder genau einen Pool."),
      fields: ["executionTarget"],
      validate: (value): Record<string, string> =>
        Boolean(value.executionTarget)
          ? {}
          : {
              executionTarget:
                "Wähle genau eine Fernmaschine oder genau einen Pool.",
            },
    },
    {
      id: "repository",
      title: t("Welches Repository gehört dazu?"),
      description: t(
        "Optional. Du kannst auch ohne Repository fortfahren und es später verbinden.",
      ),
      fields: [],
      showExtra: true,
    },
    {
      id: "identity",
      title: t("Wer soll als Commit-Autor erscheinen?"),
      description: data?.commitIdentity?.name
        ? t("Persönliche Identität: {name} <{email}>.", data.commitIdentity)
        : t(
            "Beide Felder leer lassen, um die persönliche Commit-Identität des Projektbesitzers zu verwenden.",
          ),
      fields: [],
      advancedFields: ["commitName", "commitEmail"],
      advancedLabel: t("Commit-Identität anpassen"),
    },
  ];
}

function ProjectSettings({
  project,
  onClose,
}: {
  project: Project;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const user = useSessionUser();
  const { data: config } = useQuery<ProjectConfigData>(PROJECT_CONFIG, {
    keys: user?.id === "initial-admin",
  });
  const data = projectConfig(config);

  return (
    <Editor
      title={t("Projekteinstellungen")}
      placement="top"
      fields={projectFields(data, t).filter(
        (field) =>
          !projectEditorValue({ ...project }).executionTarget ||
          field.key !== "executionTarget",
      )}
      initial={projectEditorValue({ ...project })}
      renderExtra={(value, patch) => (
        <ProjectRepository value={value} patch={patch} keys={data?.sshKeys} />
      )}
      onClose={onClose}
      onSave={(input) =>
        api.mutate(
          "mutation($input:ProjectInput!){saveProject(input:$input){id}}",
          { input: projectInput(input) },
        )
      }
    />
  );
}

function MoveProject({
  project,
  onClose,
}: {
  project: Project;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const { data: targets } = useQuery<ProjectConfigData>(PROJECT_CONFIG, {
    keys: false,
  });
  const config = projectConfig(targets);
  const field = projectFields(config, t).find(
    (field) => field.key === "executionTarget",
  )!;
  const current = projectEditorValue({ ...project }).executionTarget;
  const request = (machineId: string, poolId: string) =>
    api.mutate(
      "mutation($projectId:String!,$machineId:String,$poolId:String){moveProject(projectId:$projectId,machineId:$machineId,poolId:$poolId)}",
      { projectId: project.id, machineId, poolId },
      { announce: false },
    );
  return (
    <Editor
      title={t("Projekt umziehen")}
      renderExtra={() => (
        <p className="text-sm text-muted">
          {t(
            "Zentrale überträgt den Arbeitsbereich samt Git-Daten und verwaltetem Projektspeicher. Nach der Prüfung räumt Zentrale das alte Setup auf. Am Ziel startet bei Bedarf eine frische VM. Laufende Unterhaltungen und Jobs werden gestoppt. Schließe vorher die Editoren und Terminals des Projekts.",
          )}
        </p>
      )}
      fields={[
        {
          ...field,
          options: field.options?.filter((option) => option.key !== current),
        },
      ]}
      initial={{ executionTarget: "" }}
      submitLabel={t("Umzug starten")}
      onClose={onClose}
      onSave={async (value) => {
        const target = String(value.executionTarget);
        await request(
          target.startsWith("machine:") ? target.slice(8) : "",
          target.startsWith("pool:") ? target.slice(5) : "",
        );
        if (
          !location.hash.startsWith(
            `#/projects/${encodeURIComponent(project.id)}`,
          )
        )
          location.hash = `#/projects/${encodeURIComponent(project.id)}`;
      }}
    />
  );
}
