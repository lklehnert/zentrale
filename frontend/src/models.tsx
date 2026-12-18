import {
  Button,
  Card,
  Input,
  Label,
  ListBox,
  Select,
  TextField,
} from "@heroui/react";
import { useEffect, useState, type ReactNode } from "react";
import { Autocomplete } from "react-aria-components";

import { useAPI, useQuery } from "./api";
import type { LanguageModel, Provider } from "./generated";
import type { ModelSelection as ModelChoice } from "./model-selection";
import { ModelMetadataEditor } from "./model-metadata";
import { ReasoningSelect } from "./reasoning";
import { ActionsMenu } from "./actions-menu";
import { useI18n } from "./preferences";
import { Empty, Failure, Inspect, Loading, useAction } from "./ui";
import { Icon } from "./icons";

const modelFields =
  "id name providerId contextWindow inputPrice outputPrice cachedPrice pricesKnown metadataEstimated reasoningLevels";

export function useModels(
  providerId: string,
  totalModels?: number,
  projectId = "",
) {
  const [search, setSearch] = useState("");
  const [offset, setOffset] = useState(0);
  const key = projectId + ":" + providerId + ":" + search;
  const pageSize = 50;
  const result = useQuery<{ models: LanguageModel[] }>(
    `query($providerId:String!,$search:String!,$offset:Int!,$projectId:String!){models(providerId:$providerId,search:$search,limit:50,offset:$offset,projectId:$projectId){${modelFields}}}`,
    { providerId, search, offset, projectId },
  );
  const [collection, setCollection] = useState<{
    key: string;
    models: LanguageModel[];
    hasMore: boolean;
  }>();

  useEffect(() => {
    if (!result.data) {
      return;
    }

    const page = result.data.models;
    setCollection((previous) => {
      const items = offset > 0 && previous?.key === key ? previous.models : [];
      const merged = new Map(items.map((model) => [model.id, model]));
      for (const model of page) merged.set(model.id, model);

      return {
        key,
        models: [...merged.values()],
        hasMore: page.length === pageSize,
      };
    });
  }, [result.data, key, offset]);

  const current = collection?.key === key ? collection : undefined;

  return {
    error: result.error,
    data: current ? { models: current.models } : undefined,
    loading: !current && result.loading,
    fetching: result.loading,
    search,
    setSearch: (value: string) => {
      setSearch(value);
      setOffset(0);
    },
    more: () => setOffset((value) => value + pageSize),
    hasMore: Boolean(
      current?.hasMore &&
      (search !== "" || current.models.length < (totalModels ?? Infinity)),
    ),
  };
}

type ModelChoiceFormProps = {
  providers: Pick<Provider, "id" | "name">[];
  value: ModelChoice;
  role?: "main" | "approver" | "humanizer" | "policy_handover";
  showReasoning?: boolean;
  projectId?: string;
  secondaryAction?: ReactNode;
  onApply: (choice: ModelChoice, model?: LanguageModel) => void | Promise<void>;
};

export function ModelChooser({
  title,
  onChange,
  onClose,
  ...form
}: Omit<ModelChoiceFormProps, "onApply"> & {
  title: string;
  onChange: (choice: ModelChoice, model?: LanguageModel) => void;
  onClose: () => void;
}) {
  return (
    <Inspect title={title} onClose={onClose} placement="top">
      <ModelChoiceForm
        {...form}
        onApply={(choice, model) => {
          onChange(choice, model);
          onClose();
        }}
      />
    </Inspect>
  );
}

export function ModelChoiceForm({
  providers,
  value,
  role = "main",
  showReasoning = true,
  projectId,
  secondaryAction,
  onApply,
}: ModelChoiceFormProps) {
  const { t } = useI18n();
  const action = useAction();
  const [draft, setDraft] = useState(value);
  const [catalogModel, setCatalogModel] = useState<LanguageModel>();
  const [providerId, setProviderId] = useState(
    providers.some((provider) => provider.id === value.providerId)
      ? value.providerId
      : providers[0]?.id || "",
  );

  const providerPicker =
    providers.length > 1 ? (
      <Select
        value={providerId || null}
        onChange={(id) => setProviderId(String(id ?? ""))}
        className="min-w-0 flex-1 sm:max-w-52"
      >
        <Label className="sr-only">{t("Provider")}</Label>
        <Select.Trigger className="h-10 min-w-0">
          <Select.Value className="truncate" />
          <Select.Indicator className="shrink-0" />
        </Select.Trigger>
        <Select.Popover>
          <ListBox>
            {providers.map((provider) => (
              <ListBox.Item
                key={provider.id}
                id={provider.id}
                textValue={provider.name}
              >
                <Label>{provider.name}</Label>
                <ListBox.ItemIndicator />
              </ListBox.Item>
            ))}
          </ListBox>
        </Select.Popover>
      </Select>
    ) : null;

  return (
    <div className="space-y-3">
      {providers.length === 1 && (
        <p className="truncate text-xs font-medium text-muted">
          {providers[0].name}
        </p>
      )}
      {providerId && (
        <ModelChoiceList
          key={providerId}
          providerId={providerId}
          projectId={projectId}
          value={draft}
          providerPicker={providerPicker}
          onChoose={(model) => {
            setCatalogModel(model);
            setDraft((previous) =>
              previous.providerId === providerId &&
              previous.modelId === model.id
                ? previous
                : { providerId, modelId: model.id, reasoningLevel: "" },
            );
          }}
        />
      )}
      <Failure message={action.error} />
      <div className="flex flex-wrap items-end gap-3">
        {showReasoning &&
          role !== "humanizer" &&
          role !== "policy_handover" &&
          draft.modelId &&
          draft.providerId === providerId && (
            <div className="min-w-0 flex-1 basis-36">
              <ReasoningSelect
                choice={draft}
                onChange={setDraft}
                role={role}
                projectId={projectId}
              />
            </div>
          )}
        <div className="ml-auto flex flex-wrap items-center justify-end gap-2">
          {secondaryAction}
          <Button
            className="min-h-11"
            isPending={action.busy}
            isDisabled={!draft.modelId || draft.providerId !== providerId}
            onPress={() =>
              action.run(
                async () => {
                  await onApply(draft, catalogModel);
                },
                "default",
                { announce: false },
              )
            }
          >
            {t("Auswahl übernehmen")}
          </Button>
        </div>
      </div>
    </div>
  );
}

export function ModelSearch() {
  const { t } = useI18n();
  return (
    <TextField aria-label={t("Modelle suchen")} className="min-w-0 flex-1">
      <div className="relative">
        <Icon
          name="search"
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted"
        />
        <Input
          className="h-10 w-full pl-9"
          placeholder={t("Name oder Modell-ID")}
        />
      </div>
    </TextField>
  );
}

function ModelChoiceList({
  providerId,
  projectId,
  value,
  providerPicker,
  onChoose,
}: {
  providerId: string;
  projectId?: string;
  value: ModelChoice;
  providerPicker: ReactNode;
  onChoose: (model: LanguageModel) => void;
}) {
  const { t, numberLocale } = useI18n();
  const api = useAPI();
  const models = useModels(providerId, undefined, projectId);

  function choose(id: string) {
    const model = models.data?.models.find((candidate) => candidate.id === id);
    if (model) onChoose(model);
  }

  return (
    <Autocomplete inputValue={models.search} onInputChange={models.setSearch}>
      <div className="space-y-2.5">
        <div className="flex flex-col gap-2 sm:flex-row">
          {providerPicker}
          <ModelSearch />
        </div>
        <div className="h-[min(36dvh,17rem)] min-h-28 overflow-y-auto overscroll-contain rounded-xl border border-separator p-1 [scrollbar-width:thin]">
          <Failure message={models.error} onRetry={() => api.refresh()} />
          {models.loading ? (
            <div className="flex h-full items-center justify-center">
              <Loading />
            </div>
          ) : models.error && !models.data ? null : !models.data?.models
              .length ? (
            <Empty>{t("Keine passenden Modelle")}</Empty>
          ) : (
            <ListBox
              aria-label={t("Sprachmodelle")}
              selectionMode="single"
              selectedKeys={
                new Set(
                  value.providerId === providerId && value.modelId
                    ? [value.modelId]
                    : [],
                )
              }
              onSelectionChange={(keys) => {
                if (keys === "all") {
                  return;
                }

                const [key] = keys;
                if (key !== undefined) choose(String(key));
              }}
              onAction={(key) => choose(String(key))}
              className="max-h-none"
            >
              {models.data.models.map((model) => (
                <ListBox.Item
                  key={model.id}
                  id={model.id}
                  textValue={`${model.name} ${model.id}`}
                  className="min-h-11 gap-2 rounded-lg py-1.5 ps-2.5 pe-8 data-[selected]:bg-accent/10"
                >
                  <div className="min-w-0 flex-1">
                    <Label className="block truncate text-sm font-medium">
                      {model.name || model.id}
                    </Label>
                    {model.name &&
                      model.name.toLowerCase() !== model.id.toLowerCase() && (
                        <p className="truncate font-mono text-xs text-muted">
                          {model.id}
                        </p>
                      )}
                  </div>
                  {model.contextWindow > 0 && (
                    <span
                      title={t("Tokens Kontext")}
                      className="shrink-0 text-xs tabular-nums text-muted"
                    >
                      {model.contextWindow.toLocaleString(numberLocale)}{" "}
                      {t("Tokens")}
                    </span>
                  )}
                  <ListBox.ItemIndicator />
                </ListBox.Item>
              ))}
            </ListBox>
          )}
          {models.hasMore && (
            <Button
              variant="secondary"
              className="mt-1 min-h-10 w-full"
              isDisabled={models.fetching}
              onPress={models.more}
            >
              {t("Mehr anzeigen")}
            </Button>
          )}
        </div>
      </div>
    </Autocomplete>
  );
}

export function ProviderModels({ provider }: { provider: Provider }) {
  const { t, numberLocale } = useI18n();
  const api = useAPI();
  const models = useModels(provider.id, provider.modelCount);
  const action = useAction();
  const [editing, setEditing] = useState<LanguageModel | null>(null);

  return (
    <section aria-label={t("Sprachmodelle")} className="min-w-0">
      <div className="space-y-4">
        <div className="flex flex-wrap items-end gap-3">
          <TextField
            className="min-w-0 flex-1 basis-48 gap-2"
            value={models.search}
            onChange={models.setSearch}
          >
            <Label>{t("Modelle suchen")}</Label>
            <Input
              className="min-h-11"
              type="search"
              placeholder={t("Name oder Modell-ID")}
            />
          </TextField>
          <Button
            variant="ghost"
            aria-label={t("Modelle aktualisieren")}
            className="min-h-11"
            isPending={action.busy || provider.catalogStatus === "loading"}
            onPress={() =>
              action.run(() =>
                api.mutate(
                  "mutation($providerId:String!){refreshModels(providerId:$providerId)}",
                  { providerId: provider.id },
                ),
              )
            }
          >
            <Icon name="refresh" />
            {t("Aktualisieren")}
          </Button>
        </div>
        <Failure
          message={models.error || action.error}
          onRetry={() => api.refresh()}
        />
        {models.loading ? (
          <Loading />
        ) : models.error && !models.data ? null : !models.data?.models
            .length ? (
          <Empty>
            {t(
              "Keine passenden Modelle. Modellliste beim Provider aktualisieren.",
            )}
          </Empty>
        ) : (
          <div className="space-y-3">
            {models.data.models.map((model) => (
              <Card key={model.id} variant="secondary" className="min-w-0">
                <Card.Content className="gap-0">
                  <div className="flex min-w-0 items-start justify-between gap-3">
                    <div className="min-w-0 space-y-1">
                      <h3 className="font-medium text-sm break-words leading-6">
                        {model.name}
                      </h3>
                      <p className="text-xs font-mono break-all text-muted leading-5">
                        {model.id}
                      </p>
                    </div>
                    <ActionsMenu
                      label={t("Aktionen für {name}", { name: model.name })}
                      actions={[
                        {
                          id: "test",
                          label: t("Modell testen"),
                          isDisabled: action.busy,
                          onAction: () =>
                            action.run(() =>
                              api.mutate(
                                "mutation($providerId:String!,$modelId:String!){testProvider(providerId:$providerId,modelId:$modelId)}",
                                { providerId: provider.id, modelId: model.id },
                              ),
                            ),
                        },
                        {
                          id: "metadata",
                          label: t("Metadaten ergänzen"),
                          onAction: () => setEditing(model),
                        },
                      ]}
                    />
                  </div>
                  <dl className="mt-3 grid grid-cols-2 gap-x-4 gap-y-3 text-xs sm:grid-cols-4">
                    <div className="space-y-1">
                      <dt className="text-muted">
                        {t("Kontextfenster (Tokens)")}
                      </dt>
                      <dd className="font-mono tabular-nums">
                        {model.contextWindow.toLocaleString(numberLocale)}
                        {model.metadataEstimated ? ` · ${t("geschätzt")}` : ""}
                      </dd>
                    </div>
                    {model.pricesKnown ? (
                      (
                        [
                          ["Input", model.inputPrice],
                          ["Output", model.outputPrice],
                          ["Cache", model.cachedPrice],
                        ] as const
                      ).map(([label, price]) => (
                        <div key={label} className="space-y-1">
                          <dt className="text-muted">
                            {label} <span>{t("USD / 1 Mio.")}</span>
                          </dt>
                          <dd className="font-mono tabular-nums">
                            {price.toLocaleString(numberLocale, {
                              maximumFractionDigits: 6,
                            })}
                          </dd>
                        </div>
                      ))
                    ) : (
                      <div className="space-y-1 sm:col-span-3">
                        <dt className="text-muted">{t("Preise")}</dt>
                        <dd>{t("Preis unbekannt")}</dd>
                      </div>
                    )}
                  </dl>
                </Card.Content>
              </Card>
            ))}
          </div>
        )}
        {models.hasMore && (
          <Button
            className="min-h-11"
            variant="secondary"
            isDisabled={models.fetching}
            onPress={models.more}
          >
            {t("Mehr anzeigen")}
          </Button>
        )}
      </div>
      {editing && (
        <ModelMetadataEditor model={editing} onClose={() => setEditing(null)} />
      )}
    </section>
  );
}
