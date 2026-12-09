import {
  Button,
  FieldError,
  Input,
  Label,
  Link,
  TextField,
} from "@heroui/react";
import { useState, type ReactNode } from "react";

import { useAPI } from "./api";
import { CommitIdentitySettings } from "./commit-identity";
import { GitConnections } from "./git-connections";
import { HuggingFaceSettings } from "./huggingface-connection";
import { ModelPresetSettings } from "./model-presets";
import { HumanizerSettings } from "./humanizer-settings";
import { useI18n } from "./preferences";
import { useRoute } from "./navigation";
import { useSidebar } from "./shell";
import { Failure, Inspect, Title, useAction } from "./ui";
import { AccountSettings } from "./account-settings";
import { FileShareSettings } from "./file-share-settings";
import { ShortChatEmailSettings } from "./short-chat-email-settings";
import { ShortChatSettings } from "./short-chat-settings";
import { ShortChatMemorySettings } from "./short-chat-memory";
import { PolicyHandoverSettings } from "./policy-handover-settings";

type SettingsSection = { id: string; label: string; content: ReactNode };

function SettingsPage({
  title,
  page,
  sections,
}: {
  title: string;
  page: "settings" | "admin-settings";
  sections: [SettingsSection, ...SettingsSection[]];
}) {
  const { t } = useI18n();
  const { projectId: sectionId } = useRoute();
  const active = sections.find(({ id }) => id === sectionId) ?? sections[0];

  return (
    <>
      <Title>{t(title)}</Title>
      <nav
        aria-label={t(title)}
        className="mb-6 flex flex-wrap gap-x-4 border-b border-separator"
      >
        {sections.map(({ id, label }) => (
          <Link
            key={id}
            href={`#/${page}/${id}`}
            aria-current={id === active.id ? "page" : undefined}
            className="min-h-11 border-b-2 border-transparent px-1 text-sm text-muted no-underline aria-[current=page]:border-accent aria-[current=page]:font-medium aria-[current=page]:text-foreground"
          >
            {t(label)}
          </Link>
        ))}
      </nav>
      <div
        key={active.id}
        className="max-w-4xl min-w-0 space-y-6 divide-y divide-separator [&>*+*]:pt-6"
      >
        {active.content}
      </div>
    </>
  );
}

export function Settings({
  admin,
  initialAccount,
}: {
  admin: boolean;
  initialAccount: boolean;
}) {
  const { t } = useI18n();
  const sidebar = useSidebar();
  const sections: [SettingsSection, ...SettingsSection[]] = [
    {
      id: "account",
      label: "Konto",
      content: (
        <>
          {sidebar && (
            <Button
              variant="secondary"
              className="min-h-11"
              onPress={sidebar.preferences}
            >
              {t("Darstellung und Sprache")}
            </Button>
          )}
          <CommitIdentitySettings />
        </>
      ),
    },
    {
      id: "connections",
      label: "Verbindungen",
      content: (
        <>
          <GitConnections />
          <HuggingFaceSettings />
          {admin && initialAccount && (
            <div>
              <Link className="min-h-11" href="#/admin-settings/connections">
                {t("GitHub-API-Zugang")}
              </Link>
            </div>
          )}
        </>
      ),
    },
    { id: "chat", label: "Chat", content: <ShortChatMemorySettings /> },
  ];
  if (admin)
    sections.splice(2, 0, {
      id: "models",
      label: "Modelle",
      content: <ModelPresetSettings personal />,
    });

  return (
    <SettingsPage
      title="Persönliche Einstellungen"
      page="settings"
      sections={sections}
    />
  );
}

export function AdminSettings({
  oidc,
  initialAccount,
}: {
  oidc: boolean;
  initialAccount: boolean;
}) {
  const sections: [SettingsSection, ...SettingsSection[]] = [
    {
      id: "accounts",
      label: "Konten",
      content: <AccountSettings oidc={oidc} />,
    },
    { id: "models", label: "Modelle", content: <ModelPresetSettings /> },
    {
      id: "chat",
      label: "Chat",
      content: (
        <>
          <ShortChatSettings />
          <ShortChatEmailSettings />
          <HumanizerSettings />
        </>
      ),
    },
    {
      id: "sharing",
      label: "Freigaben und Richtlinien",
      content: (
        <>
          <FileShareSettings />
          <PolicyHandoverSettings />
        </>
      ),
    },
  ];
  if (initialAccount)
    sections.push({
      id: "connections",
      label: "Verbindungen",
      content: <GitHubAPIAccess />,
    });

  return (
    <SettingsPage
      title="Admin-Einstellungen"
      page="admin-settings"
      sections={sections}
    />
  );
}

function GitHubAPIAccess() {
  const { t } = useI18n();
  const api = useAPI();
  const [open, setOpen] = useState(false);
  const [token, setToken] = useState("");
  const action = useAction();
  const close = () => {
    setOpen(false);
    setToken("");
    action.clearError();
  };
  return (
    <section aria-labelledby="github-api-access-title" className="space-y-3">
      <h2 id="github-api-access-title" className="font-medium">
        {t("GitHub-API-Zugang")}
      </h2>
      <Button
        variant="ghost"
        className="min-h-11 text-muted"
        onPress={() => setOpen(true)}
      >
        {t("Erweiterter API-Zugang")}
      </Button>
      {open && (
        <Inspect
          title={t("GitHub-API-Zugang")}
          isBusy={action.busy}
          onClose={close}
        >
          <form
            className="space-y-4"
            onSubmit={(event) => {
              event.preventDefault();
              if (action.busy || !token.trim()) return;
              void action.run(async () => {
                await api.mutate(
                  "mutation($token:String!){setGitHubToken(token:$token)}",
                  { token },
                );
                close();
              });
            }}
          >
            <p className="text-sm leading-6 text-muted">
              {t(
                "Optionaler Token für GitHub-API-Werkzeuge. Die Repo-Auswahl verwendet die Git-Verbindung.",
              )}
            </p>
            <TextField
              type="password"
              value={token}
              onChange={setToken}
              isDisabled={action.busy}
              autoComplete="off"
              className="min-w-0 gap-2"
            >
              <Label>{t("GitHub-Token")}</Label>
              <Input className="min-h-11" />
              <FieldError />
            </TextField>
            <Failure message={action.error} />
            <div className="flex flex-wrap justify-end gap-2">
              <Button
                type="button"
                variant="ghost"
                className="mr-auto min-h-11"
                isDisabled={action.busy}
                onPress={() =>
                  action.run(async () => {
                    await api.mutate(
                      "mutation($token:String!){setGitHubToken(token:$token)}",
                      { token: "" },
                    );
                    close();
                  })
                }
              >
                {t("Gespeicherten API-Token entfernen")}
              </Button>
              <Button
                type="button"
                variant="ghost"
                className="min-h-11"
                isDisabled={action.busy}
                onPress={close}
              >
                {t("Abbrechen")}
              </Button>
              <Button
                type="submit"
                className="min-h-11"
                isPending={action.busy}
                isDisabled={!token.trim() || action.busy}
              >
                {t("Speichern")}
              </Button>
            </div>
          </form>
        </Inspect>
      )}
    </section>
  );
}
