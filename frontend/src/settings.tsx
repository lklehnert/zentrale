import { Button, Link } from "@heroui/react";
import { useState, type ReactNode } from "react";

import { RustView } from "./rust-view";
import { useI18n } from "./preferences";
import { useRoute } from "./navigation";
import { useSidebar } from "./shell";
import { Title } from "./ui";
import { RustDialog, SettingsButton, type Dialog } from "./rust-dialog";

function Summary({ name }: { name: string }) {
  const [dialog, open] = useState<Dialog>();
  return (
    <>
      <RustView
        view="SettingsView"
        source={name}
        edit={(value) => open(JSON.parse(value))}
      />
      {dialog && <RustDialog {...dialog} onClose={() => open(undefined)} />}
    </>
  );
}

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

export function Settings({ admin }: { admin: boolean }) {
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
          <Summary name="identity" />
        </>
      ),
    },
    {
      id: "connections",
      label: "Verbindungen",
      content: (
        <>
          <Summary name="git" />
          <Summary name="hf" />
        </>
      ),
    },
    {
      id: "chat",
      label: "Chat",
      content: <SettingsButton mode="memory" label={t("Erinnerungen")} />,
    },
  ];
  if (admin)
    sections.splice(2, 0, {
      id: "models",
      label: "Modelle",
      content: (
        <SettingsButton
          mode="model-defaults"
          label={t("Persönliche Modellstandards")}
        />
      ),
    });

  return (
    <SettingsPage
      title="Persönliche Einstellungen"
      page="settings"
      sections={sections}
    />
  );
}

export function AdminSettings() {
  const { t } = useI18n();
  const sections: [SettingsSection, ...SettingsSection[]] = [
    {
      id: "accounts",
      label: "Konten",
      content: <Summary name="accounts" />,
    },
    {
      id: "models",
      label: "Modelle",
      content: (
        <SettingsButton
          mode="model-releases"
          label={t("Modellfreigaben und Standards")}
        />
      ),
    },
    {
      id: "chat",
      label: "Chat",
      content: (
        <>
          <section className="space-y-3">
            <h2 className="text-base font-medium">{t("Reguläre Chats")}</h2>
            <p className="text-sm text-muted">
              {t(
                "Lege fest, wo reguläre Chats Befehle ausführen und wie lange ihre Daten aufbewahrt werden.",
              )}
            </p>
            <div className="flex flex-wrap gap-2">
              <SettingsButton
                mode="retention"
                label={t("Reguläre Chats konfigurieren")}
              />
              <SettingsButton
                mode="prompt"
                label={t("Systemprompt ergänzen")}
              />
              <SettingsButton
                mode="private"
                label={t("Private Chats konfigurieren")}
              />
              <SettingsButton
                mode="knowledge"
                label={t("Wissensbasis verwalten")}
              />
            </div>
          </section>
          <Summary name="mail" />
          <Summary name="web" />
          <SettingsButton mode="humanizer" label="Humanizer" />
        </>
      ),
    },
    {
      id: "vpn",
      label: "VPN",
      content: <SettingsButton mode="vpn" label={t("Ausgehendes VPN")} />,
    },
    {
      id: "sharing",
      label: "Freigaben und Richtlinien",
      content: <SettingsButton mode="shares" label={t("Dateifreigaben")} />,
    },
  ];

  return (
    <SettingsPage
      title="Admin-Einstellungen"
      page="admin-settings"
      sections={sections}
    />
  );
}
