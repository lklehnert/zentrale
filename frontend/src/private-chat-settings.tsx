import { Button } from "@heroui/react";
import { useState } from "react";
import { useAPI, useQuery } from "./api";
import type { ModelProvider, PrivateChatSettings } from "./generated";
import type { ModelSelection } from "./model-selection";
import { ModelChooser } from "./models";
import { useI18n } from "./preferences";
import { Failure, Inspect, useAction } from "./ui";

export function PrivateChatConfiguration() {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const { data, error } = useQuery<{
    privateChatSettings: PrivateChatSettings;
    modelProviders: ModelProvider[];
  }>(
    `query{privateChatSettings{model{providerId modelId reasoningLevel} searchProvider} modelProviders{id name}}`,
  );
  return (
    <>
      <Button
        variant="secondary"
        isDisabled={!data}
        onPress={() => setOpen(true)}
      >
        {t("Private Chats konfigurieren")}
      </Button>
      <Failure message={error} />
      {open && data && (
        <PrivateEditor
          settings={data.privateChatSettings}
          providers={data.modelProviders}
          close={() => setOpen(false)}
        />
      )}
    </>
  );
}

function PrivateEditor({
  settings,
  providers,
  close,
}: {
  settings: PrivateChatSettings;
  providers: ModelProvider[];
  close: () => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const action = useAction();
  const [model, setModel] = useState<ModelSelection>(settings.model);
  const [search, setSearch] = useState(settings.searchProvider);
  const [key, setKey] = useState("");
  const [picking, setPicking] = useState(false);
  const save = (disable = false) =>
    action.run(async () => {
      const { modelId, providerId, reasoningLevel } = model;
      await api.mutate(
        `mutation($input:PrivateChatSettingsInput!,$key:String){savePrivateChatSettings(input:$input,searchKey:$key){searchProvider}}`,
        {
          input: {
            model: disable ? {} : { modelId, providerId, reasoningLevel },
            searchProvider: disable ? "off" : search,
          },
          key: disable ? undefined : key.trim() || undefined,
        },
      );
      close();
    });
  return (
    <Inspect
      title={t("Private Chats konfigurieren")}
      onClose={close}
      isBusy={action.busy}
    >
      <div className="space-y-4">
        <p className="text-sm text-muted">
          {t(
            "Dieses Modell wird für private Chats aller Benutzer freigegeben. Ohne Auswahl bleiben private Chats deaktiviert. Es gibt keinen automatischen Anbieterwechsel.",
          )}
        </p>
        <div className="grid gap-1">
          <span>{t("Privates Standardmodell")}</span>
          <Button
            variant="secondary"
            className="h-auto whitespace-normal break-all"
            onPress={() => setPicking(true)}
          >
            {model.modelId
              ? `${providers.find((p) => p.id === model.providerId)?.name ?? model.providerId} · ${model.modelId} ${model.reasoningLevel}`
              : t("Modell auswählen")}
          </Button>
        </div>
        <label className="grid gap-1">
          {t("Privater Suchanbieter")}
          <select
            className="min-h-10 rounded-lg border border-border bg-surface px-3"
            value={search}
            onChange={(e) => {
              setSearch(e.target.value);
              setKey("");
            }}
          >
            <option value="off">{t("Deaktiviert")}</option>
            <option value="tinfoil">Tinfoil · TEE</option>
            <option value="parallel">Parallel · EU</option>
          </select>
        </label>
        {search !== "off" && (
          <label className="grid gap-1">
            {t(
              search === "tinfoil"
                ? "Tinfoil-API-Schlüssel"
                : "Parallel-API-Schlüssel",
            )}
            <input
              autoComplete="off"
              type="password"
              className="min-h-10 rounded-lg border border-border bg-surface px-3"
              value={key}
              onChange={(e) => setKey(e.target.value)}
            />
            {settings.searchProvider === search && (
              <span className="text-sm text-muted">
                {t("Leer lassen, um den gespeicherten Wert zu behalten.")}
              </span>
            )}
            <span className="text-sm text-muted">
              {t(
                search === "tinfoil"
                  ? "Verschlüsselt bis zur geprüften TEE. Exa erhält gefilterte Suchbegriffe, Context.dev die vollständigen URLs. Der Filter für persönliche Daten gilt nur für Suchbegriffe."
                  : "Parallel verarbeitet Suchanfragen und Seitenabrufe am EU-Endpunkt ohne Speicherung der Inhalte (ZDR). Beim Abruf können URLs die EU verlassen.",
              )}
            </span>
          </label>
        )}
        <Failure message={action.error} />
        <div className="flex flex-wrap justify-end gap-2">
          {settings.model.modelId && (
            <Button
              variant="danger"
              isDisabled={action.busy}
              onPress={() => save(true)}
            >
              {t("Deaktivieren")}
            </Button>
          )}
          <Button
            isDisabled={
              !model.modelId ||
              (search !== "off" &&
                search !== settings.searchProvider &&
                !key.trim())
            }
            isPending={action.busy}
            onPress={() => save()}
          >
            {t("Speichern")}
          </Button>
        </div>
        {picking && (
          <ModelChooser
            title={t("Privates Standardmodell")}
            providers={providers}
            value={model}
            onChange={setModel}
            onClose={() => setPicking(false)}
          />
        )}
      </div>
    </Inspect>
  );
}
