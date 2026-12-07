import { Button, Card, Link } from "@heroui/react";
import { useEffect, useState } from "react";

import { CONFIG, useAPI, useQuery } from "./api";
import type { Config } from "./config";
import type { LanguageModel } from "./generated";
import type {
  ModelSelection as ModelChoice,
  ModelSelections as ModelDefaults,
} from "./model-selection";
import { ModelChooser } from "./models";
import { ReasoningSelect } from "./reasoning";
import { useI18n } from "./preferences";
import { Failure, Loading, useAction } from "./ui";

export function GlobalModelDefaults() {
  const { t } = useI18n();
  const api = useAPI();
  const { data, loading, error } = useQuery<Config>(CONFIG);
  const [draft, setDraft] = useState<ModelDefaults>();
  const [choosing, setChoosing] = useState(false);
  const action = useAction();
  const defaults = draft ?? data?.modelDefaults;
  const providers =
    data?.providers.filter(
      (provider) => provider.connected && provider.modelCount > 0,
    ) ?? [];

  // Server refreshes update the summary; local choices survive errors until saved.
  useEffect(() => {
    if (
      data &&
      draft &&
      JSON.stringify(draft) === JSON.stringify(data.modelDefaults)
    )
      setDraft(undefined);
  }, [data, draft]);

  if (loading && !data) {
    return <Loading />;
  }

  return (
    <section aria-labelledby="global-models-title" className="min-w-0">
      <div className="mb-5 max-w-2xl space-y-1.5">
        <h2 id="global-models-title" className="text-base font-medium">
          {t("Standardmodelle")}
        </h2>
      </div>
      <Failure message={error || action.error} onRetry={() => api.refresh()} />
      {defaults && (
        <Card variant="secondary">
          <Card.Content className="divide-y divide-separator">
            <div className="grid min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-3 py-4">
              <div className="min-w-0">
                {defaults.main.modelId ? (
                  <SelectedModel
                    role="main"
                    choice={defaults.main}
                    onChange={(choice) =>
                      setDraft({ ...defaults, main: choice })
                    }
                    providerName={
                      data?.providers.find(
                        (provider) => provider.id === defaults.main.providerId,
                      )?.name ?? ""
                    }
                  />
                ) : (
                  <p className="text-sm text-muted">
                    {t("Noch nicht ausgewählt")}
                  </p>
                )}
              </div>
              <Button
                className="min-h-11 shrink-0"
                size="sm"
                variant="secondary"
                isDisabled={!providers.length || action.busy}
                onPress={() => setChoosing(true)}
              >
                {t(defaults.main.modelId ? "Ändern" : "Auswählen")}
              </Button>
            </div>
          </Card.Content>
        </Card>
      )}
      {data && !providers.length && (
        <p className="mt-3 text-sm text-muted">
          {t("Zuerst einen Provider verbinden und seine Modelle laden.")}{" "}
          <Link href="#/providers" className="text-sm">
            {t("Provider konfigurieren")}
          </Link>
        </p>
      )}
      {draft && (
        <div className="mt-4 flex flex-wrap items-center justify-end gap-2 border-t border-separator pt-4">
          <p role="status" className="mr-auto text-sm text-muted">
            {t("Nicht gespeicherte Änderungen")}
          </p>
          <Button
            variant="ghost"
            className="min-h-11"
            isDisabled={action.busy}
            onPress={() => {
              setDraft(undefined);
              action.clearError();
            }}
          >
            {t("Verwerfen")}
          </Button>
          <Button
            className="min-h-11"
            isPending={action.busy}
            isDisabled={!draft.main.modelId}
            onPress={() =>
              action.run(async () => {
                await api.mutate(
                  "mutation($input:ModelDefaultsInput!){setModelDefaults(input:$input)}",
                  { input: draft },
                );
              })
            }
          >
            {t("Modell-Defaults speichern")}
          </Button>
        </div>
      )}
      {choosing && defaults && (
        <ModelChooser
          title={t("Hauptmodell auswählen")}
          providers={providers}
          value={defaults.main}
          role="main"
          onClose={() => setChoosing(false)}
          onChange={(choice) => setDraft({ ...defaults, main: choice })}
        />
      )}
    </section>
  );
}

function SelectedModel({
  role,
  choice,
  providerName,
  onChange,
}: {
  role: "main" | "approver";
  choice: ModelChoice;
  providerName: string;
  onChange: (choice: ModelChoice) => void;
}) {
  const { data } = useQuery<{ model: LanguageModel | null }>(
    "query($providerId:String!,$modelId:String!){model(providerId:$providerId,modelId:$modelId){id name}}",
    { providerId: choice.providerId, modelId: choice.modelId },
  );
  return (
    <div className="min-w-0 space-y-1 text-sm">
      <p className="break-words font-medium">
        {data?.model?.name || choice.modelId}
      </p>
      <p className="break-words text-xs text-muted">{providerName}</p>
      <ReasoningSelect choice={choice} onChange={onChange} role={role} />
    </div>
  );
}
