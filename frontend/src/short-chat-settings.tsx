import { useI18n } from "./preferences";
import { SettingsButton } from "./rust-dialog";

const actions = {
  retention: "Kurzchats konfigurieren",
  prompt: "Systemprompt ergänzen",
  private: "Private Chats konfigurieren",
  knowledge: "Wissensbasis verwalten",
};

export function ShortChatSettings() {
  const { t } = useI18n();
  return (
    <section className="space-y-3">
      <h2 className="text-base font-medium">{t("Kurzchats")}</h2>
      <p className="text-sm text-muted">
        {t(
          "Lege fest, wo Kurzchats bei Bedarf Befehle ausführen und wie lange ihre Daten aufbewahrt werden.",
        )}
      </p>
      <div className="flex flex-wrap gap-2">
        {(Object.keys(actions) as (keyof typeof actions)[]).map((id) => (
          <SettingsButton key={id} mode={id} label={t(actions[id])} />
        ))}
      </div>
    </section>
  );
}
