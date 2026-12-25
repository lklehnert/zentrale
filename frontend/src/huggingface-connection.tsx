import { Button, Chip } from "@heroui/react";
import { RustDialog } from "./rust-dialog";
import { useState } from "react";

import { ActionsMenu } from "./actions-menu";
import type { HuggingFaceConnection } from "./generated";
import { useI18n } from "./preferences";
import { useResourcePage } from "./resource-page";
import { Failure, Loading } from "./ui";

const connectionFields = `connected userName authMode oauthConfigured`;
const connectionQuery = `query{huggingFaceConnection{${connectionFields}}}`;
type ConnectionDialog =
  "hf-token" | "hf-oauth" | "hf-configure" | "hf-disconnect";

export function HuggingFaceSettings() {
  const { t } = useI18n();
  const resource = useResourcePage<{
    huggingFaceConnection: HuggingFaceConnection | null;
  }>(connectionQuery);
  const [dialog, setDialog] = useState<ConnectionDialog>();
  const connection = resource.data?.huggingFaceConnection;

  return (
    <section
      aria-labelledby="huggingface-settings-title"
      className="border-t border-separator pt-8"
    >
      <div className="space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h2 id="huggingface-settings-title" className="font-medium">
            Hugging Face
          </h2>
          {connection && (
            <Chip
              size="sm"
              variant="soft"
              color={connection.connected ? "success" : "default"}
            >
              {t(connection.connected ? "Verbunden" : "Nicht verbunden")}
            </Chip>
          )}
        </div>
        <p className="text-sm leading-6 text-muted">
          {t("Datensätze für Agenten freigeben.")}
        </p>
        <Failure message={resource.error} onRetry={resource.retry} />
        {resource.loading && !connection && <Loading />}
        {connection?.connected && (
          <div className="min-w-0 space-y-1 text-sm">
            <p className="break-all">{connection.userName}</p>
            {connection.authMode === "oauth" && (
              <p className="text-muted">{t("Über OAuth verbunden")}</p>
            )}
          </div>
        )}
        {connection && (
          <div className="flex items-center justify-between gap-2">
            <Button
              variant="secondary"
              className="min-h-11"
              onPress={() =>
                setDialog(connection.oauthConfigured ? "hf-oauth" : "hf-token")
              }
            >
              {t(connection.connected ? "Verwalten" : "Verbinden")}
            </Button>
            <ActionsMenu
              label={t("Aktionen für {name}", { name: "Hugging Face" })}
              isDisabled={resource.busy}
              actions={[
                {
                  id: "configure",
                  label: t("OAuth-App konfigurieren"),
                  onAction: () => setDialog("hf-configure"),
                },
                {
                  id: "token",
                  label: t(
                    connection.connected
                      ? "Token ersetzen"
                      : "Mit Token verbinden",
                  ),
                  onAction: () => setDialog("hf-token"),
                },
                ...(connection.connected
                  ? [
                      {
                        id: "disconnect",
                        label: t("Trennen"),
                        onAction: () => setDialog("hf-disconnect"),
                      },
                    ]
                  : []),
              ]}
            />
          </div>
        )}
      </div>
      {connection && dialog && (
        <RustDialog mode={dialog} onClose={() => setDialog(undefined)} />
      )}
    </section>
  );
}
