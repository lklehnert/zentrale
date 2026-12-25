import {
  Button,
  Input,
  Label,
  Link,
  ListBox,
  Select,
  TextField,
} from "@heroui/react";
import { useEffect, useRef, useState } from "react";

import { useAPI, useQuery } from "./api";
import type { Config } from "./config";
import type { Agent, ModelProvider } from "./generated";
import { ModelChooser } from "./models";
import type { ModelSelection } from "./model-selection";
import { conversationHref } from "./navigation";
import { useI18n } from "./preferences";
import { useSessionUser } from "./session";
import { Empty, Failure, Inspect, Loading, useAction } from "./ui";

export function NewConversation({
  projectId,
  onClose,
}: {
  projectId: string;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const user = useSessionUser();
  const admin = user?.role === "admin";
  const { data, error, loading } = useQuery<Pick<Config, "projects">>(`{
    projects(limit:500){id name archived permission operation { active }}
  }`);
  const [selected, setSelected] = useState(projectId);
  const [models, setModels] = useState<{
    projectId: string;
    main?: ModelSelection;
  }>();
  const [picking, setPicking] = useState(false);
  const [githubUrl, setGitHubUrl] = useState("");
  const [separateWorktree, setSeparateWorktree] = useState(false);
  const active = useRef(true);
  const action = useAction();
  const projects = (data?.projects ?? []).filter(
    (project) =>
      !project.archived &&
      !project.operation?.active &&
      project.permission !== "reader",
  );
  const selectedID = selected || (projects.length === 1 ? projects[0].id : "");
  const permittedID = projects.some((project) => project.id === selectedID)
    ? selectedID
    : "";
  const catalog = useQuery<
    Pick<Config, "modelDefaults"> & { modelProviders: ModelProvider[] }
  >(
    `query($projectId:String!){
      modelProviders(projectId:$projectId,includePersonal:true){id name kind personal}
      modelDefaults(projectId:$projectId){main{modelId}}
    }`,
    { projectId: permittedID },
    { enabled: Boolean(permittedID) },
  );
  const privateProviders = (catalog.data?.modelProviders ?? []).filter(
    (provider) => provider.personal,
  );
  const selection = models?.projectId === permittedID ? models : undefined;

  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, []);

  const defaults = catalog.data?.modelDefaults;
  const ready = Boolean(defaults?.main.modelId);
  const canCreate = Boolean((selection?.main ?? defaults?.main)?.modelId);
  const create = async (id: string, choices?: typeof selection) => {
    const result = await api.mutate<{ createAgent: Agent }>(
      "mutation($projectId:String!,$name:String!,$main:ModelChoiceInput,$githubUrl:String,$separateWorktree:Boolean){createAgent(projectId:$projectId,name:$name,main:$main,githubUrl:$githubUrl,separateWorktree:$separateWorktree){id}}",
      {
        projectId: id,
        name: t("Neue Unterhaltung"),
        main: choices?.main,
        githubUrl: githubUrl.trim() || undefined,
        separateWorktree,
      },
    );
    if (!active.current) {
      return;
    }

    location.hash = conversationHref(id, result.createAgent.id) + "&compose=1";
    onClose();
  };

  return (
    <Inspect title={t("Neuer Agent")} onClose={onClose} isBusy={action.busy}>
      <div className="space-y-5">
        <Failure
          message={error || catalog.error || action.error}
          onRetry={error ? () => api.refresh() : undefined}
        />
        {loading || action.busy ? (
          <Loading />
        ) : !projects.length ? (
          <Empty
            action={
              admin && (
                <Link href="#/projects?new=1" onPress={onClose}>
                  {t("Projekt anlegen")}
                </Link>
              )
            }
          >
            {t(
              admin
                ? "Lege zuerst ein Projekt mit einer Arbeitsmaschine an."
                : "Keine geteilten Arbeitsverzeichnisse verfügbar.",
            )}
          </Empty>
        ) : !ready &&
          permittedID &&
          !catalog.loading &&
          !privateProviders.length ? (
          <Empty
            action={
              <div className="flex flex-wrap justify-center gap-3">
                {admin && (
                  <Link href="#/admin-settings" onPress={onClose}>
                    {t("Standardmodelle auswählen")}
                  </Link>
                )}
                <Link href="#/providers?scope=personal" onPress={onClose}>
                  {t("Persönlichen Provider verbinden")}
                </Link>
              </div>
            }
          >
            {t("Modell auswählen")}
          </Empty>
        ) : (
          <form
            className="space-y-5"
            onSubmit={(event) => {
              event.preventDefault();
              if (permittedID)
                void action.run(() => create(permittedID, selection));
            }}
          >
            <p className="text-sm leading-6 text-muted">
              {t("In welchem Projekt möchtest du arbeiten?")}
            </p>
            <Select
              value={permittedID || null}
              onChange={(id) => setSelected(String(id ?? ""))}
              className="gap-2"
              isRequired
            >
              <Label>{t("Projekt")}</Label>
              <Select.Trigger className="min-h-11">
                <Select.Value />
                <Select.Indicator />
              </Select.Trigger>
              <Select.Popover>
                <ListBox>
                  {projects.map((project) => (
                    <ListBox.Item
                      id={project.id}
                      key={project.id}
                      textValue={project.name}
                    >
                      <Label>{project.name}</Label>
                      <ListBox.ItemIndicator />
                    </ListBox.Item>
                  ))}
                </ListBox>
              </Select.Popover>
            </Select>
            <TextField value={githubUrl} onChange={setGitHubUrl} type="url">
              <Label>{t("GitHub-Link (optional)")}</Label>
              <Input
                placeholder="https://github.com/owner/repo/issues/123"
                maxLength={512}
                autoComplete="off"
              />
              <p className="text-sm text-muted">
                {t(
                  "Öffentliches Issue oder Pull Request als Kontext, nicht als Freigabe.",
                )}
              </p>
            </TextField>
            <label className="flex items-start gap-2 text-sm">
              <input
                type="checkbox"
                className="mt-1"
                checked={separateWorktree}
                onChange={(event) => setSeparateWorktree(event.target.checked)}
              />
              <span>
                {t("Separater Branch für diese Aufgabe")}
                <small className="block text-muted">
                  {t(
                    "Benötigt ein Git-Repository in der Projekt-VM. Trennt Arbeitsstände, nicht Berechtigungen.",
                  )}
                </small>
              </span>
            </label>
            {privateProviders.length > 0 && (
              <Button
                type="button"
                variant="secondary"
                onPress={() => setPicking(true)}
              >
                {t("Modell")}:{" "}
                {selection?.main?.modelId ||
                  defaults?.main?.modelId ||
                  t("Standard")}
              </Button>
            )}
            <div className="flex justify-end">
              <Button
                type="submit"
                isDisabled={!permittedID || catalog.loading || !canCreate}
                className="min-h-11"
              >
                {t("Unterhaltung starten")}
              </Button>
            </div>
          </form>
        )}
      </div>
      {picking && privateProviders.length > 0 && (
        <ModelChooser
          title={t("Modell")}
          providers={privateProviders}
          projectId={permittedID}
          role="main"
          value={
            selection?.main ?? {
              providerId: "",
              modelId: "",
              reasoningLevel: "",
            }
          }
          onChange={(choice) =>
            setModels({
              ...selection,
              projectId: permittedID,
              main: choice,
            })
          }
          onClose={() => setPicking(false)}
        />
      )}
    </Inspect>
  );
}
