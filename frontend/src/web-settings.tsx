import { Button } from "@heroui/react";
import { useState } from "react";

import { useAPI, useQuery } from "./api";
import type { WebSettings as SavedWebSettings } from "./generated";
import { useI18n } from "./preferences";
import { Editor, Failure, type Field } from "./ui";

const choices = [
  {
    key: "auto",
    label: "Automatisch",
    description:
      "Nutzt die Websuche des Modellanbieters, falls verfügbar. Andernfalls sucht die Zentrale mit den eingerichteten Suchdiensten und ruft Webseiten direkt ab.",
  },
  {
    key: "parallel",
    label: "Parallel · EU",
    description:
      "Parallel verarbeitet Suchanfragen und Seitenabrufe am EU-Endpunkt ohne Speicherung der Inhalte (ZDR). Beim Abruf können URLs die EU verlassen.",
  },
  {
    key: "tinfoil",
    label: "Tinfoil · TEE",
    description:
      "Verschlüsselt bis zur geprüften TEE. Exa erhält gefilterte Suchbegriffe, Context.dev die vollständigen URLs. Der Filter für persönliche Daten gilt nur für Suchbegriffe.",
  },
];

function choice(provider: unknown) {
  return choices.find(({ key }) => key === provider) ?? choices[0];
}

export function WebSettings() {
  const { t } = useI18n();
  const api = useAPI();
  const [open, setOpen] = useState(false);
  const { data, error } = useQuery<{ webSettings: SavedWebSettings }>(
    "query{webSettings{provider parallelKeySet tinfoilKeySet}}",
  );
  const settings = data?.webSettings;

  return (
    <section className="space-y-3" aria-labelledby="web-settings-title">
      <h2 id="web-settings-title" className="text-base font-medium">
        {t("Websuche und Seitenabruf")}
      </h2>
      <p className="text-sm leading-6 text-muted">
        {t(
          "Gilt für Kurzchats und Projektagenten ab der nächsten Nachricht. Ein fest gewählter Dienst ersetzt die Websuche des Modells. Bei Fehlern findet kein Anbieterwechsel statt.",
        )}
      </p>
      <Failure message={error} />
      <div className="flex flex-wrap items-center gap-3">
        <Button
          variant="secondary"
          isDisabled={!settings}
          onPress={() => setOpen(true)}
        >
          {t("Websuche konfigurieren")}
        </Button>
        {settings && (
          <span className="text-sm text-muted">
            {t(choice(settings.provider).label)}
          </span>
        )}
      </div>
      {open && settings && (
        <Editor
          title={t("Websuche konfigurieren")}
          initial={{ provider: settings.provider }}
          transform={(next, prev) =>
            next.provider === prev.provider ? next : { provider: next.provider }
          }
          fields={({ provider }) => {
            const fields: Field[] = [
              {
                key: "provider",
                type: "select",
                label: "Suchanbieter",
                options: choices,
                description: choice(provider).description,
                required: true,
              },
            ];
            if (provider !== "auto") {
              const stored =
                provider === "parallel"
                  ? settings.parallelKeySet
                  : settings.tinfoilKeySet;
              fields.push({
                key: "apiKey",
                type: "password",
                label:
                  provider === "parallel"
                    ? "Parallel-API-Schlüssel"
                    : "Tinfoil-API-Schlüssel",
                required: !stored,
                description: stored
                  ? "Leer lassen, um den gespeicherten Wert zu behalten."
                  : undefined,
              });
            }
            if (settings.parallelKeySet && provider !== "parallel")
              fields.push({
                key: "removeParallel",
                type: "check",
                label: "Gespeicherten Parallel-Schlüssel löschen",
              });
            if (settings.tinfoilKeySet && provider !== "tinfoil")
              fields.push({
                key: "removeTinfoil",
                type: "check",
                label: "Gespeicherten Tinfoil-Schlüssel löschen",
              });
            return fields;
          }}
          onClose={() => setOpen(false)}
          onSave={async ({
            provider,
            apiKey,
            removeParallel,
            removeTinfoil,
          }) => {
            const key = String(apiKey ?? "").trim() || undefined;
            await api.mutate(
              "mutation($provider:String!,$parallelKey:String,$tinfoilKey:String){saveWebSettings(provider:$provider,parallelKey:$parallelKey,tinfoilKey:$tinfoilKey){provider}}",
              {
                provider,
                parallelKey:
                  provider === "parallel"
                    ? key
                    : removeParallel
                      ? ""
                      : undefined,
                tinfoilKey:
                  provider === "tinfoil" ? key : removeTinfoil ? "" : undefined,
              },
            );
          }}
        />
      )}
    </section>
  );
}
