import { useQuery } from "./api";
import { useI18n } from "./preferences";
import { SettingsButton } from "./rust-dialog";
import { Failure } from "./ui";

export function ShortChatEmailSettings() {
  const { t } = useI18n();
  const { data, error } = useQuery<{
    shortChatEmailSettings: { enabled: boolean };
  }>("{shortChatEmailSettings{enabled}}");
  const settings = data?.shortChatEmailSettings;

  return (
    <section className="space-y-3" aria-labelledby="short-chat-email-title">
      <h2 id="short-chat-email-title" className="text-base font-medium">
        {t("Kurzchats per E-Mail")}
      </h2>
      <p className="text-sm leading-6 text-muted">
        {t(
          "E-Mails von zugelassenen Absendern starten einen privaten Kurzchat. Die Antwort und bereitgestellte Dateien gehen an die Absenderadresse.",
        )}
      </p>
      <Failure message={error} />
      <div className="flex flex-wrap items-center gap-3">
        <SettingsButton
          mode="mail"
          label={t("Mailbox konfigurieren")}
          disabled={!settings}
        />
        {settings && (
          <span className="text-sm text-muted">
            {t(settings.enabled ? "Aktiv" : "Deaktiviert")}
          </span>
        )}
      </div>
    </section>
  );
}
