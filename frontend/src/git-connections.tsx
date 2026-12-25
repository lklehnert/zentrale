import { Alert, Button, Card, Chip } from "@heroui/react";
import { useState } from "react";

import { RustDialog } from "./rust-dialog";
import { ResourceContent, useResourcePage } from "./resource-page";
import { ActionsMenu } from "./actions-menu";
import type { GitConnection } from "./generated";
import { useI18n } from "./preferences";
import { Failure } from "./ui";

export const gitConnectionFields =
  "id kind name baseUrl clientId privateNetwork configured connected userName reauthorizationRequired";

export const gitConnectionsQuery = `query{gitConnections{${gitConnectionFields}}}`;

export function gitName(kind: string) {
  const names: Record<string, string> = {
    github: "GitHub",
    gitlab: "GitLab",
    gitea: "Gitea",
    forgejo: "Forgejo",
  };

  return names[kind] ?? kind;
}

export function gitConnectionLabel(connection: GitConnection) {
  if (connection.kind === "github" || connection.kind === "gitlab") {
    return gitName(connection.kind);
  }

  const name = connection.name || gitName(connection.kind);
  return connection.baseUrl
    ? `${name} · ${new URL(connection.baseUrl).host}`
    : name;
}

function newGitInstance(kind: string): GitConnection {
  return {
    id: "",
    kind,
    name: "",
    baseUrl: "",
    clientId: "",
    privateNetwork: false,
    configured: false,
    connected: false,
    userName: "",
    reauthorizationRequired: false,
  };
}

export function GitConnections() {
  const { t } = useI18n();
  const resource = useResourcePage<{
    gitConnections: GitConnection[];
  }>(gitConnectionsQuery);
  const { data } = resource;
  const [selected, setSelected] = useState<{
    connection: GitConnection;
    configure?: boolean;
  }>();

  return (
    <section
      aria-labelledby="git-connections-title"
      className="space-y-4 border-t border-separator pt-8"
    >
      <div>
        <h2 id="git-connections-title" className="font-medium">
          {t("Git-Verbindungen")}
        </h2>
        <p className="mt-2 text-sm leading-6 text-muted">
          {t(
            "Repositories auswählen oder erstellen. Die Zentrale verwaltet den passenden Deploy-Key automatisch.",
          )}
        </p>
      </div>
      <Failure message={resource.error} onRetry={resource.retry} />
      <ResourceContent resource={resource} items={data?.gitConnections}>
        <div className="grid gap-3 sm:grid-cols-2">
          {data?.gitConnections.map((connection) => (
            <Card key={connection.id} variant="secondary">
              <Card.Content className="gap-4">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <h3 className="font-medium">
                    {gitConnectionLabel(connection)}
                  </h3>
                  <Chip
                    size="sm"
                    color={
                      connection.reauthorizationRequired
                        ? "warning"
                        : connection.connected
                          ? "success"
                          : "default"
                    }
                    variant="soft"
                  >
                    {t(
                      connection.reauthorizationRequired
                        ? "Erneut anmelden"
                        : connection.connected
                          ? "Verbunden"
                          : "Nicht verbunden",
                    )}
                  </Chip>
                </div>
                <p className="break-all text-sm text-muted">
                  {connection.connected
                    ? connection.userName
                    : connection.baseUrl}
                </p>
                {connection.reauthorizationRequired && (
                  <Alert status="warning">
                    <Alert.Content>
                      <Alert.Description>
                        {t(
                          "Für Änderungen an GitHub-Actions-Workflows bitte die GitHub-Verbindung erneut autorisieren.",
                        )}
                      </Alert.Description>
                    </Alert.Content>
                  </Alert>
                )}
                <div className="flex items-center justify-end gap-2">
                  {(!connection.connected ||
                    connection.reauthorizationRequired) && (
                    <Button
                      variant="secondary"
                      className="mr-auto min-h-11"
                      onPress={() => setSelected({ connection })}
                    >
                      {t(
                        connection.reauthorizationRequired
                          ? "Erneut anmelden"
                          : "Verbinden",
                      )}
                    </Button>
                  )}
                  <ActionsMenu
                    label={t("Aktionen für {name}", {
                      name: gitConnectionLabel(connection),
                    })}
                    isDisabled={resource.busy}
                    actions={[
                      {
                        id: "configure",
                        label: t("OAuth-App konfigurieren"),
                        onAction: () =>
                          setSelected({ connection, configure: true }),
                      },
                      ...(connection.connected
                        ? [
                            {
                              id: "sign-in",
                              label: t("Erneut anmelden"),
                              onAction: () => setSelected({ connection }),
                            },
                            {
                              id: "disconnect",
                              label: t("Trennen"),
                              destructive: true,
                              onAction: () =>
                                resource.mutate(
                                  "mutation($connectionId:String!){disconnectGitConnection(connectionId:$connectionId)}",
                                  { connectionId: connection.id },
                                ),
                            },
                          ]
                        : []),
                    ]}
                  />
                </div>
              </Card.Content>
            </Card>
          ))}
        </div>
      </ResourceContent>
      <div className="flex flex-wrap gap-2">
        {(["gitea", "forgejo"] as const).map((kind) => (
          <Button
            key={kind}
            variant="secondary"
            className="min-h-11"
            onPress={() => setSelected({ connection: newGitInstance(kind) })}
          >
            {t("{name} hinzufügen", { name: gitName(kind) })}
          </Button>
        ))}
      </div>
      {selected && (
        <GitConnect
          connection={selected.connection}
          key={selected.connection.id || selected.connection.kind}
          configureOnly={selected.configure}
          onClose={() => setSelected(undefined)}
        />
      )}
    </section>
  );
}

export function GitConnect({
  connection,
  onClose,
  configureOnly = false,
}: {
  connection: GitConnection;
  onClose: () => void;
  configureOnly?: boolean;
}) {
  return (
    <RustDialog
      mode={configureOnly ? "git-configure" : "git-connect"}
      value={connection}
      onClose={onClose}
    />
  );
}
