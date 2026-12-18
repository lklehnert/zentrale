import { Button, Link, ListBox } from "@heroui/react";
import { useState } from "react";
import {
  Autocomplete,
  Tab,
  TabList,
  TabPanel,
  Tabs,
} from "react-aria-components";
import { useAPI, useQuery } from "./api";
import { chatModelFields } from "./chat-model-select";
import type { ModelChoice, ModelProvider } from "./generated";
import { Icon } from "./icons";
import { emptyChoice } from "./model-presets";
import { modelSelectionKey, type ModelSelection } from "./model-selection";
import { ModelChoiceForm, ModelSearch } from "./models";
import { useI18n } from "./preferences";
import { Empty, Failure, Inspect, Loading, useAction } from "./ui";

const modelQuery = `query($agentId:String!,$projectId:String!,$project:Boolean!) {
  conversationModels(agentId:$agentId) {
    main { ${chatModelFields} }
    approver @include(if:$project) { ${chatModelFields} }
  }
  conversationModelPresets(agentId:$agentId) { ${chatModelFields} }
  modelProviders(projectId:$projectId,includePersonal:true) { id name personal }
}`;

const changeModel =
  "mutation($agentId:String!,$role:String!,$choice:ModelChoiceInput!){setConversationModel(agentId:$agentId,role:$role,choice:$choice)}";

export function ConversationModelDialog({
  agentId,
  projectId = "",
  shortChat = false,
  onClose,
}: {
  agentId: string;
  projectId?: string;
  shortChat?: boolean;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const action = useAction();
  const [view, setView] = useState("");
  const { data, error, loading } = useQuery<{
    conversationModels: { main: ModelChoice; approver?: ModelChoice };
    conversationModelPresets?: ModelChoice[] | null;
    modelProviders: ModelProvider[];
  }>(modelQuery, { agentId, projectId, project: !shortChat });
  const providers = data?.modelProviders ?? [];
  const main = data?.conversationModels.main;
  const presets = data?.conversationModelPresets;
  const privateProviders = providers.filter((provider) => provider.personal);
  const reviewerProvider = shortChat
    ? undefined
    : providers.find((provider) => provider.id === main?.providerId);
  const reviewer = data?.conversationModels.approver;
  const setModel = (
    role: "main" | "approver",
    { providerId, modelId, reasoningLevel }: ModelSelection,
  ) =>
    action.run(() =>
      api.mutate(changeModel, {
        agentId,
        role,
        choice: { providerId, modelId, reasoningLevel },
      }),
    );

  function picker() {
    if (!main) return null;

    const views = [];
    if (presets) {
      views.push({
        id: "presets",
        label: t("Freigegeben"),
        content: (
          <ConversationPresets
            presets={presets}
            value={main}
            providers={providers}
            disabled={action.busy}
            onSelect={(choice) => setModel("main", choice)}
          />
        ),
      });
    }
    const catalogProviders = presets ? privateProviders : providers;
    if (catalogProviders.length) {
      views.push({
        id: "catalog",
        label: t(presets ? "Persönlich" : "Modellkatalog"),
        content: (
          <ModelChoiceForm
            providers={catalogProviders}
            value={main}
            projectId={projectId}
            onApply={(choice) => setModel("main", choice)}
          />
        ),
      });
    }
    if (reviewerProvider) {
      views.push({
        id: "reviewer",
        label: t("Codex-Prüfmodell"),
        content: (
          <ModelChoiceForm
            key={reviewerProvider.id + ":" + (reviewer?.modelId ?? "")}
            providers={[reviewerProvider]}
            role="approver"
            showReasoning={false}
            value={reviewer ?? emptyChoice}
            projectId={projectId}
            onApply={(choice) => setModel("approver", choice)}
            secondaryAction={
              reviewer?.modelId && (
                <Button
                  variant="ghost"
                  isDisabled={action.busy}
                  onPress={() => setModel("approver", emptyChoice)}
                >
                  {t("Codex-Standard verwenden")}
                </Button>
              )
            }
          />
        ),
      });
    }
    if (!views.length) {
      return (
        <Empty
          action={
            <Link href="#/providers" onPress={onClose}>
              {t("Provider konfigurieren")}
            </Link>
          }
        >
          {t("Zuerst einen Provider verbinden und seine Modelle laden.")}
        </Empty>
      );
    }

    const active = views.find((item) => item.id === view) ?? views[0];
    const reviewing = active.id === "reviewer";
    const saved = reviewing ? reviewer : main;
    const provider = reviewing
      ? reviewerProvider
      : providers.find((item) => item.id === main.providerId);
    const display = saved?.displayName || saved?.modelId;
    return (
      <div className="space-y-3">
        <div
          role="group"
          aria-label={t(reviewing ? "Aktives Prüfmodell" : "Aktives Modell")}
          className="flex min-w-0 items-center justify-between gap-3 rounded-xl border border-separator bg-default/35 px-3 py-2.5"
        >
          <div className="min-w-0">
            <div className="text-xs font-medium text-muted">
              {t(reviewing ? "Aktives Prüfmodell" : "Aktives Modell")}
            </div>
            <div
              className="truncate text-sm font-semibold"
              title={saved?.modelId}
            >
              {display || t(reviewing ? "Codex-Standard" : "Modell auswählen")}
            </div>
            {(saved?.providerName || provider) && (
              <div className="truncate text-xs text-muted">
                {saved?.providerName || provider?.name}
                {saved?.modelId &&
                  display !== saved.modelId &&
                  ` · ${saved.modelId}`}
              </div>
            )}
          </div>
          {!reviewing && saved?.reasoningLevel && (
            <span
              className="shrink-0 rounded-md bg-surface px-2 py-1 text-xs text-muted"
              aria-label={t("Denkintensität")}
            >
              {saved.reasoningLevel}
            </span>
          )}
        </div>
        {views.length === 1 ? (
          active.content
        ) : (
          <Tabs
            selectedKey={active.id}
            onSelectionChange={(key) => setView(String(key))}
            keyboardActivation="manual"
            className="space-y-3"
          >
            <TabList
              aria-label={t("Modelle der Unterhaltung")}
              className="flex gap-0.5 overflow-x-auto rounded-lg bg-default/55 p-1 [scrollbar-width:none]"
            >
              {views.map((item) => (
                <Tab
                  key={item.id}
                  id={item.id}
                  isDisabled={action.busy && item.id !== active.id}
                  className="min-h-9 flex-1 cursor-pointer rounded-md px-2.5 py-2 text-center text-xs font-medium whitespace-nowrap text-muted outline-none data-[focus-visible]:ring-2 data-[focus-visible]:ring-accent data-[hovered]:bg-default data-[selected]:bg-surface data-[selected]:text-foreground data-[selected]:shadow-sm sm:text-sm"
                >
                  {item.label}
                </Tab>
              ))}
            </TabList>
            {views.map((item) => (
              <TabPanel key={item.id} id={item.id} className="outline-none">
                {item.content}
              </TabPanel>
            ))}
          </Tabs>
        )}
      </div>
    );
  }

  return (
    <Inspect
      title={t("Modelle der Unterhaltung")}
      onClose={onClose}
      isBusy={action.busy}
      placement="center"
    >
      <Failure
        message={error || action.error}
        onRetry={error ? () => api.refresh() : undefined}
      />
      {loading ? <Loading /> : picker()}
    </Inspect>
  );
}

function ConversationPresets({
  presets,
  providers,
  value,
  disabled,
  onSelect,
}: {
  presets: ModelChoice[];
  providers: ModelProvider[];
  value: ModelSelection;
  disabled: boolean;
  onSelect: (choice: ModelChoice) => void;
}) {
  const { t } = useI18n();
  const [query, setQuery] = useState("");
  const current = modelSelectionKey(value);
  const items = presets.map((choice) => ({
    choice,
    id: modelSelectionKey(choice),
    name: choice.displayName?.trim() || choice.modelId,
    provider:
      choice.providerName ||
      providers.find((provider) => provider.id === choice.providerId)?.name ||
      choice.providerId,
  }));
  const search = query.toLowerCase().trim();
  const matches = items.filter(({ choice, name, provider }) =>
    `${name} ${provider} ${choice.modelId} ${choice.reasoningLevel}`
      .toLowerCase()
      .includes(search),
  );
  if (!items.length) return <Empty>{t("Keine Modelle freigegeben.")}</Empty>;

  function choose(id: string) {
    const item = items.find((item) => item.id === id);
    if (!disabled && item && id !== current) onSelect(item.choice);
  }

  return (
    <Autocomplete inputValue={query} onInputChange={setQuery}>
      <div className="space-y-2.5">
        <ModelSearch />
        <ListBox
          aria-label={t("Freigegebene Modelle")}
          disabledKeys={disabled ? items.map((item) => item.id) : []}
          onAction={(id) => choose(String(id))}
          className="max-h-[min(42dvh,20rem)] overflow-y-auto overscroll-contain rounded-xl border border-separator p-1 [scrollbar-width:thin]"
          renderEmptyState={() => <Empty>{t("Keine passenden Modelle")}</Empty>}
        >
          {matches.map(({ choice, id, name, provider }) => (
            <ListBox.Item
              key={id}
              id={id}
              textValue={`${name} · ${provider} · ${choice.reasoningLevel || t("Standard")}`}
              aria-current={id === current || undefined}
              className={`min-h-11 gap-2 rounded-lg px-2.5 py-1.5 ${id === current ? "bg-accent/10" : ""}`}
            >
              <div className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium">
                  {name}
                </span>
                <span className="block truncate text-xs text-muted">
                  {provider}
                </span>
              </div>
              <span className="shrink-0 text-xs text-muted">
                {choice.reasoningLevel || t("Standard")}
              </span>
              <span className="flex size-4 shrink-0 items-center justify-center text-accent">
                {id === current && <Icon name="check" className="size-3.5" />}
              </span>
            </ListBox.Item>
          ))}
        </ListBox>
      </div>
    </Autocomplete>
  );
}
