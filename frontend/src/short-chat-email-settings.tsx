import { Button } from "@heroui/react";
import { useState } from "react";

import { useAPI, useQuery } from "./api";
import type { ShortChatEmailSettings as MailSettings } from "./generated";
import { useI18n } from "./preferences";
import { Editor, Failure, type Field } from "./ui";

const selection = `enabled protocol endpoint folder username passwordSet authService
  allowedDomains aliasesOnly aliases{address username} smtp smtpSecurity smtpUsername smtpPasswordSet from`;

function lines(value: unknown) {
  return String(value ?? "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
}

export function ShortChatEmailSettings() {
  const { t } = useI18n();
  const api = useAPI();
  const [open, setOpen] = useState(false);
  const { data, error } = useQuery<{ shortChatEmailSettings: MailSettings }>(
    `query{shortChatEmailSettings{${selection}}}`,
  );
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
        <Button
          variant="secondary"
          isDisabled={!settings}
          onPress={() => setOpen(true)}
        >
          {t("Mailbox konfigurieren")}
        </Button>
        {settings && (
          <span className="text-sm text-muted">
            {t(settings.enabled ? "Aktiv" : "Deaktiviert")}
          </span>
        )}
      </div>
      {open && settings && (
        <Editor
          title={t("Mailbox konfigurieren")}
          initial={{
            ...settings,
            allowedDomains: settings.allowedDomains?.join("\n") ?? "",
            aliases:
              settings.aliases
                ?.map(({ address, username }) => `${address} = ${username}`)
                .join("\n") ?? "",
          }}
          fields={(value) => {
            const jmap = value.protocol === "jmap";
            const enabled = value.enabled === true;
            const fields: Field[] = [
              {
                key: "enabled",
                type: "check",
                label: "E-Mail-Kurzchats aktivieren",
              },
              {
                key: "protocol",
                type: "select",
                label: "Abrufprotokoll",
                options: [
                  { key: "imap", label: "IMAP" },
                  { key: "pop3", label: "POP3" },
                  { key: "jmap", label: "JMAP" },
                ],
              },
              {
                key: "endpoint",
                label: jmap ? "JMAP-Sitzungs-URL" : "Posteingangsserver",
                placeholder: jmap
                  ? "https://mail.example.org/.well-known/jmap"
                  : `mail.example.org:${value.protocol === "pop3" ? 995 : 993}`,
                required: enabled,
              },
              {
                key: "username",
                label: "Mailbox-Benutzername",
                description: jmap
                  ? "Für ein JMAP-Bearer-Token leer lassen."
                  : undefined,
                required: enabled && !jmap,
              },
              {
                key: "password",
                type: "password",
                label: jmap
                  ? "Mailbox-Passwort oder Token"
                  : "Mailbox-Passwort",
                description: settings.passwordSet
                  ? "Leer lassen, um den gespeicherten Wert zu behalten."
                  : undefined,
              },
            ];
            if (value.protocol !== "pop3") {
              fields.push({
                key: "folder",
                label: "Mailbox-Ordner",
                description: "Leer lassen, um den Posteingang zu verwenden.",
              });
            }
            fields.push(
              {
                key: "authService",
                label: "Vertrauenswürdige Authentifizierungsdienst-ID",
                placeholder: "mx.example.org",
                description:
                  "Der Eingangsserver muss SPF und DKIM prüfen, von außen eingeschleuste Prüfergebnisse mit seiner ID entfernen und eigene Authentication-Results setzen.",
                required: enabled,
              },
              {
                key: "allowedDomains",
                type: "textarea",
                label: "Erlaubte Absenderdomänen",
                placeholder: "example.org",
                description:
                  "Eine exakte Domäne pro Zeile. Der Mailanbieter muss absichern, wer die einzelnen Absenderadressen verwenden darf.",
                required: enabled,
              },
              {
                key: "aliasesOnly",
                type: "check",
                label: "Nur ausdrücklich zugeordnete Adressen zulassen",
                description:
                  "Standardmäßig entspricht der Teil vor dem @ dem Zentrale-Benutzernamen.",
              },
              {
                key: "aliases",
                type: "textarea",
                label: "Absenderadressen zuordnen",
                placeholder: "vorname.nachname@example.org = vorname",
                description:
                  "Eine Zuordnung pro Zeile im Format Adresse = Benutzername.",
                required: enabled && value.aliasesOnly === true,
              },
              {
                key: "smtp",
                label: "SMTP-Server für Antworten",
                placeholder: "smtp.example.org:587",
                required: enabled,
              },
              {
                key: "smtpSecurity",
                label: "SMTP-Verschlüsselung",
                type: "select",
                options: [
                  { key: "starttls", label: "STARTTLS" },
                  { key: "tls", label: "TLS" },
                ],
              },
              { key: "smtpUsername", label: "SMTP-Benutzername" },
              {
                key: "smtpPassword",
                type: "password",
                label: "SMTP-Passwort",
                description: settings.smtpPasswordSet
                  ? "Leer lassen, um den gespeicherten Wert zu behalten."
                  : undefined,
              },
              {
                key: "from",
                label: "Adresse für den Antwortversand",
                type: "email",
                required: enabled,
              },
            );
            return fields;
          }}
          onClose={() => setOpen(false)}
          onSave={async (value) => {
            const aliases = lines(value.aliases).map((line) => {
              const delimiter = line.lastIndexOf("=");
              if (delimiter < 0) {
                throw new Error(
                  t(
                    "Eine Zuordnung pro Zeile im Format Adresse = Benutzername.",
                  ),
                );
              }
              return {
                address: line.slice(0, delimiter).trim(),
                username: line.slice(delimiter + 1).trim(),
              };
            });
            const {
              password,
              smtpPassword,
              passwordSet,
              smtpPasswordSet,
              ...input
            } = value;
            await api.mutate(
              `mutation($input:ShortChatEmailSettingsInput!,$password:String,$smtpPassword:String){
                saveShortChatEmailSettings(input:$input,password:$password,smtpPassword:$smtpPassword){enabled}
              }`,
              {
                input: {
                  ...input,
                  aliases,
                  allowedDomains: lines(value.allowedDomains),
                },
                password: password || undefined,
                smtpPassword: smtpPassword || undefined,
              },
            );
          }}
        />
      )}
    </section>
  );
}
