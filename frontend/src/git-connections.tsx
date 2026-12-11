import { Alert, Button, Card, Chip, Link, buttonVariants } from "@heroui/react";
import { useState } from "react";

import { useAPI } from "./api";
import {
  browserLoginRedirectURI,
  type LoginProtocol,
  useBrowserLogin,
} from "./browser-login";
import { ResourceContent, useResourcePage } from "./resource-page";
import { ActionsMenu } from "./actions-menu";
import { CodeSnippet } from "./code-snippet";
import type { GitConnection, GitLogin } from "./generated";
import { useI18n } from "./preferences";
import { Editor, Failure, Inspect, Loading } from "./ui";

export const gitConnectionFields =
  "id kind name baseUrl clientId privateNetwork configured connected userName reauthorizationRequired";

export const gitConnectionsQuery = `query{gitConnections{${gitConnectionFields}}}`;

const loginFields =
  "id connectionId method verificationUrl userCode status expiresAt interval error";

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
  const { t } = useI18n();
  const api = useAPI();
  const [current, setCurrent] = useState(connection);
  const custom = connection.kind === "gitea" || connection.kind === "forgejo";
  const [configuring, setConfiguring] = useState(
    configureOnly || !connection.configured,
  );
  if (configuring) {
    return (
      <Editor
        title={t("{name} verbinden", { name: gitName(connection.kind) })}
        initial={{
          id: current.id,
          kind: current.kind,
          name: current.name,
          baseUrl: current.baseUrl,
          clientId: current.clientId,
          clientSecret: "",
          privateNetwork: current.privateNetwork,
        }}
        fields={[
          ...(custom
            ? [{ key: "name", label: t("Name"), required: true }]
            : []),
          ...(connection.kind === "gitlab" || custom
            ? [
                {
                  key: "baseUrl",
                  label: t(custom ? "Instanz-Adresse" : "GitLab-Adresse"),
                  required: true,
                  placeholder: custom
                    ? "https://git.example.org"
                    : "https://gitlab.com",
                },
              ]
            : []),
          { key: "clientId", label: t("OAuth-App Client-ID"), required: true },
          ...(connection.kind === "gitlab" || custom
            ? [
                {
                  key: "clientSecret",
                  label: t("Client-Secret (optional)"),
                  type: "password" as const,
                  description: t(
                    "Nur für vertrauliche OAuth-Apps. Leer lassen, um ein vorhandenes Secret zu behalten.",
                  ),
                },
              ]
            : []),
          ...(custom
            ? [
                {
                  key: "privateNetwork",
                  type: "check" as const,
                  label: t("Verbindungen ins private Netzwerk erlauben"),
                  description: t(
                    "Nur für eine vertrauenswürdige interne Git-Instanz aktivieren. Link-Local- und Metadaten-Adressen bleiben gesperrt.",
                  ),
                },
              ]
            : []),
        ]}
        renderExtra={() =>
          custom ? (
            <div className="space-y-3 text-sm leading-6 text-muted">
              <p>
                {t(
                  "Auf der Instanz eine eigene OAuth-App mit PKCE (S256) registrieren. Für öffentliche Clients ist kein Client-Secret nötig.",
                )}
              </p>
              <CodeSnippet
                text={browserLoginRedirectURI()}
                label={t("OAuth-Callback-Adresse")}
                wrap
              />
              <p>
                {t(
                  connection.kind === "gitea"
                    ? "Gitea ab 1.23: Lesen des Profils sowie Schreibzugriff auf Repositories und Organisationen für Repository-Erstellung und Deploy-Keys."
                    : "Forgejo schränkt OAuth-Tokens derzeit nicht über Scopes ein: Die Anmeldung gewährt breiten Account-Zugriff. Agenten erhalten nur Repository-Deploy-Keys.",
                )}
              </p>
            </div>
          ) : (
            <p className="text-sm leading-6 text-muted">
              {t(
                connection.kind === "github"
                  ? "Einmalig eine eigene OAuth-App registrieren und den Device-Flow aktivieren."
                  : "Einmalig eine OAuth-App mit api-Berechtigung registrieren. GitLab muss den Device-Flow unterstützen.",
              )}{" "}
              <Link
                href={
                  connection.kind === "github"
                    ? "https://github.com/settings/developers"
                    : `${current.baseUrl}/-/user_settings/applications`
                }
                target="_blank"
                rel="noopener noreferrer"
              >
                {t("OAuth-App registrieren ↗")}
              </Link>
            </p>
          )
        }
        onClose={onClose}
        closeOnSave={configureOnly}
        submitLabel={t(configureOnly ? "Speichern" : "Weiter zur Anmeldung")}
        onSave={async (input) => {
          const result = await api.mutate<{
            configureGitConnection: GitConnection;
          }>(
            `mutation($input:GitConnectionConfigInput!){configureGitConnection(input:$input){${gitConnectionFields}}}`,
            { input },
            { announce: configureOnly },
          );
          setCurrent(result.configureGitConnection);
          if (!configureOnly) setConfiguring(false);
        }}
        // A successful configuration continues into the browser login in this dialog.
      />
    );
  }

  return <GitDeviceLogin connection={current} onClose={onClose} />;
}

const loginProtocol: LoginProtocol<GitLogin> = {
  begin: (api, connectionId) =>
    api
      .mutate<{ beginGitLogin: GitLogin }>(
        `mutation($connectionId:String!,$redirectUri:String){beginGitLogin(connectionId:$connectionId,redirectUri:$redirectUri){${loginFields}}}`,
        { connectionId, redirectUri: browserLoginRedirectURI() },
        { announce: false, refresh: false },
      )
      .then((result) => result.beginGitLogin),
  cancel: (api, connectionId, loginId) =>
    api.query(
      "mutation($connectionId:String!,$loginId:String!){cancelGitLogin(connectionId:$connectionId,loginId:$loginId)}",
      { connectionId, loginId },
    ),
  watch: (api, connectionId, loginId, onLogin, onError) =>
    api.watch<{ gitLogin: GitLogin | null }>(
      `query($connectionId:String!,$loginId:String!){gitLogin(connectionId:$connectionId,loginId:$loginId){${loginFields}}}`,
      { connectionId, loginId },
      (result) => onLogin(result.gitLogin),
      onError,
    ),
};

function GitDeviceLogin({
  connection,
  onClose,
}: {
  connection: GitConnection;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const { login, error, restart } = useBrowserLogin(
    connection.id,
    loginProtocol,
  );

  return (
    <Inspect
      title={t("{name} verbinden", { name: gitConnectionLabel(connection) })}
      onClose={onClose}
    >
      <div className="space-y-5">
        <Failure message={error || login?.error} />
        {!login && !error && <Loading />}
        {login?.status === "pending" && (
          <>
            <p className="text-sm leading-6 text-muted">
              {t(
                login.method === "browser"
                  ? "Auf der Anmeldeseite zustimmen. Die Zentrale erkennt die Anmeldung automatisch."
                  : "Diesen Code auf der Anmeldeseite eingeben. Die Zentrale erkennt die Anmeldung automatisch.",
              )}
            </p>
            {login.method !== "browser" && (
              <CodeSnippet
                text={login.userCode}
                label={t("Anmeldecode")}
                wrap
              />
            )}
            <Link
              className={buttonVariants({ className: "min-h-11" })}
              href={login.verificationUrl}
              target="_blank"
              rel="noopener noreferrer"
            >
              {t("Anmeldeseite öffnen ↗")}
            </Link>
            <p role="status" className="text-sm text-muted">
              {t("Warten auf Bestätigung …")}
            </p>
          </>
        )}
        {login?.status === "connected" && (
          <Alert status="success" role="status">
            <Alert.Indicator />
            <Alert.Content>
              <Alert.Title>{t("Verbunden")}</Alert.Title>
              <Alert.Description>
                {t("Du kannst jetzt Repositories auswählen und erstellen.")}
              </Alert.Description>
            </Alert.Content>
          </Alert>
        )}
        <div className="flex flex-wrap justify-end gap-2">
          {(error ||
            login?.status === "failed" ||
            login?.status === "cancelled" ||
            login?.status === "expired") && (
            <Button variant="secondary" className="min-h-11" onPress={restart}>
              {t("Anmeldung neu starten")}
            </Button>
          )}
          <Button
            variant={login?.status === "connected" ? "primary" : "ghost"}
            className="min-h-11"
            onPress={onClose}
          >
            {t(login?.status === "connected" ? "Fertig" : "Schließen")}
          </Button>
        </div>
      </div>
    </Inspect>
  );
}
