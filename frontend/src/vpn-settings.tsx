import { Button } from "@heroui/react";
import { useState } from "react";
import { useAPI, useQuery } from "./api";
import type { VPNSettings as Settings } from "./generated";
import { useI18n } from "./preferences";
import { Failure, Inspect, useAction } from "./ui";

const fields =
  "available configured enabled state endpoint addresses dns lastHandshake";
const limit = 16 * 1024;
const states: Record<string, string> = {
  active: "Tunnel aktiv",
  blocked:
    "Verkehr gesperrt. Bitte Tunnel erneut aktivieren oder VPN deaktivieren.",
  off: "VPN aus · direkte Verbindung",
  legacy:
    "Extern eingebundenes VPN-Profil aktiv. Entferne den Profil-Mount für die Verwaltung in der Zentrale.",
  unavailable: "Die VPN-Steuerung ist nicht verfügbar.",
};
const errors: Record<string, string> = {
  "invalid WireGuard profile":
    "Ungültiges WireGuard-Profil. Prüfe Schlüssel, Adressen, DNS und Endpunkt.",
  "WireGuard handshake timed out":
    "Der VPN-Server hat nicht rechtzeitig geantwortet. Prüfe Endpunkt und Schlüssel.",
  "WireGuard network configuration failed":
    "Netzwerkkonfiguration fehlgeschlagen. Prüfe WireGuard, nftables und Container-Rechte.",
};

type Action = "probe" | "save" | "enable" | "disable" | "delete";

export function VPNSettings() {
  const { t } = useI18n();
  const api = useAPI();
  const { data, error, retry } = useQuery<{ vpnSettings: Settings }>(
    `query{vpnSettings{${fields}}}`,
  );
  const current = data?.vpnSettings;
  const action = useAction();
  const [dialog, setDialog] = useState<"import" | "disable" | "delete">();
  const [profile, setProfile] = useState("");
  const [verified, setVerified] = useState("");
  const [fileError, setFileError] = useState("");
  function edit(value: string) {
    setVerified("");
    action.clearError();
    const oversized = new TextEncoder().encode(value).length > limit;
    setFileError(
      oversized ? "Das Profil darf höchstens 16 KiB groß sein." : "",
    );
    setProfile(oversized ? "" : value);
  }
  function close() {
    setDialog(undefined);
    edit("");
  }
  function change(operation: Action) {
    setVerified("");
    void action.run(
      async () => {
        try {
          const { configureVpn } = await api.mutate<{ configureVpn: Settings }>(
            `mutation($action:String!,$profile:String){configureVpn(action:$action,profile:$profile){${fields}}}`,
            {
              action: operation,
              profile: dialog === "import" ? profile : undefined,
            },
            { announce: false, refresh: false },
          );
          if (operation === "probe") setVerified(configureVpn.endpoint);
          else close();
        } finally {
          if (operation !== "probe") retry();
        }
      },
      "default",
      { announce: false },
    );
  }
  const feedback = (
    <>
      <Failure message={fileError || errors[action.error] || action.error} />
      {verified && (
        <p role="status" className="text-sm text-success">
          {t("Handshake erfolgreich")} · {verified}
        </p>
      )}
      {action.busy && (
        <p role="status" className="text-sm text-muted">
          {t("WireGuard wird geprüft …")}
        </p>
      )}
    </>
  );
  const warning = (
    <p className="text-sm leading-6 text-muted">
      {t(
        "Nach der Aktivierung müssen auch OIDC und SSH über das VPN erreichbar sein. Bei einem Ausfall sperrt die Zentrale den ausgehenden Verkehr.",
      )}
    </p>
  );
  return (
    <section className="space-y-5" aria-labelledby="vpn-title">
      <div className="space-y-2">
        <h2 id="vpn-title" className="text-base font-medium">
          {t("Ausgehendes VPN")} · WireGuard
        </h2>
        <p className="text-sm leading-6 text-muted">
          {t(
            "Gilt für die gesamte Zentrale und lokale Kurzchat-VMs. Entfernte VMs nutzen ihr eigenes Netzwerk. Direkte Verbindungen für einzelne Freigaben lassen sich unter Freigaben und Richtlinien erlauben.",
          )}
        </p>
      </div>
      <Failure message={error} onRetry={retry} />
      {current && (
        <>
          <div className="space-y-3 rounded-xl border border-separator p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span
                role="status"
                className={`text-sm font-medium ${current.state === "blocked" ? "text-danger" : ""}`}
              >
                {t(states[current.state] ?? states.unavailable)}
              </span>
              <Button
                size="sm"
                variant="ghost"
                onPress={retry}
                isDisabled={action.busy}
              >
                {t("Status aktualisieren")}
              </Button>
            </div>
            {current.endpoint && (
              <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm">
                {[
                  ["Endpunkt", current.endpoint],
                  ["Tunneladressen", current.addresses],
                  ["DNS", current.dns],
                  ...(current.enabled
                    ? [
                        [
                          "Letzter Handshake",
                          current.lastHandshake
                            ? new Date(current.lastHandshake).toLocaleString()
                            : t("Noch kein Handshake"),
                        ],
                      ]
                    : []),
                ].map(([label, value]) => (
                  <div key={label} className="contents">
                    <dt className="text-muted">{t(label)}</dt>
                    <dd className="break-all">{value}</dd>
                  </div>
                ))}
              </dl>
            )}
          </div>
          {current.available && (
            <>
              {!current.enabled && warning}
              <div className="flex flex-wrap gap-2">
                {current.configured &&
                  (!current.enabled || current.state === "blocked") && (
                    <Button
                      isDisabled={action.busy}
                      onPress={() => change("enable")}
                    >
                      {t("VPN aktivieren")}
                    </Button>
                  )}
                <Button
                  variant={current.configured ? "secondary" : "primary"}
                  isDisabled={action.busy}
                  onPress={() => {
                    edit("");
                    setDialog("import");
                  }}
                >
                  {t(
                    current.configured
                      ? "Profil wechseln"
                      : "Profil importieren",
                  )}
                </Button>
                {current.configured && (
                  <>
                    <Button
                      variant="secondary"
                      isDisabled={action.busy}
                      onPress={() => change("probe")}
                    >
                      {t("Verbindung testen")}
                    </Button>
                    <Button
                      variant="danger-soft"
                      isDisabled={action.busy}
                      onPress={() => {
                        edit("");
                        setDialog(current.enabled ? "disable" : "delete");
                      }}
                    >
                      {t(
                        current.enabled ? "VPN deaktivieren" : "Profil löschen",
                      )}
                    </Button>
                  </>
                )}
              </div>
            </>
          )}
          {!dialog && feedback}
          {dialog && (
            <Inspect
              title={t(
                dialog === "import"
                  ? "WireGuard-Profil importieren"
                  : dialog === "disable"
                    ? "VPN deaktivieren"
                    : "Profil löschen",
              )}
              onClose={close}
              isBusy={action.busy}
            >
              <div className="space-y-4 pb-2">
                {dialog === "import" ? (
                  <>
                    <p className="text-sm leading-6">
                      {t(
                        "Wähle eine .conf-Datei oder füge den Profiltext ein. Erforderlich sind ein Peer mit numerischem Endpunkt, DNS und eine Standardroute. Die Zentrale speichert das Profil verschlüsselt.",
                      )}
                    </p>
                    <input
                      aria-label={t("WireGuard-Datei")}
                      type="file"
                      accept=".conf,text/plain"
                      className="block w-full text-sm file:mr-3 file:rounded-lg file:bg-default file:px-3 file:py-2"
                      disabled={action.busy}
                      onChange={(event) => {
                        const file = event.target.files?.[0];
                        event.target.value = "";
                        if (!file) return;
                        edit("");
                        if (file.size > limit) {
                          setFileError(
                            "Das Profil darf höchstens 16 KiB groß sein.",
                          );
                          return;
                        }
                        void action.run(
                          async () => edit(await file.text()),
                          "default",
                          { announce: false },
                        );
                      }}
                    />
                    <label className="block space-y-1 text-sm">
                      {t("Profiltext einfügen")}
                      <textarea
                        rows={3}
                        className="block w-full rounded-lg border border-separator p-2 font-mono text-sm"
                        autoComplete="off"
                        spellCheck={false}
                        autoCorrect="off"
                        disabled={action.busy}
                        value=""
                        placeholder={
                          profile
                            ? t("Profil eingelesen · Schlüssel verborgen")
                            : "[Interface] …"
                        }
                        onPaste={(e) => {
                          e.preventDefault();
                          edit(e.clipboardData.getData("text/plain"));
                        }}
                        onChange={() => {}}
                      />
                    </label>
                    {warning}
                    {feedback}
                    <div className="flex flex-wrap gap-2">
                      <Button
                        variant="secondary"
                        isDisabled={!profile.trim() || action.busy}
                        onPress={() => change("probe")}
                      >
                        {t("Verbindung testen")}
                      </Button>
                      {!current.enabled && (
                        <Button
                          variant="secondary"
                          isDisabled={!profile.trim() || action.busy}
                          onPress={() => change("save")}
                        >
                          {t("Nur speichern")}
                        </Button>
                      )}
                      <Button
                        isDisabled={!profile.trim() || action.busy}
                        onPress={() => change("enable")}
                      >
                        {t(current.enabled ? "VPN wechseln" : "VPN aktivieren")}
                      </Button>
                    </div>
                  </>
                ) : (
                  <>
                    <p>
                      {t(
                        dialog === "disable"
                          ? "Die Zentrale und lokale VMs verbinden sich danach direkt. Der Schutz bei Tunnelausfall endet sofort."
                          : "Das gespeicherte WireGuard-Profil einschließlich der Schlüssel wird gelöscht.",
                      )}
                    </p>
                    {feedback}
                    <div className="flex flex-wrap gap-2">
                      <Button
                        variant="secondary"
                        onPress={close}
                        isDisabled={action.busy}
                      >
                        {t("Abbrechen")}
                      </Button>
                      <Button
                        variant="danger"
                        isDisabled={action.busy}
                        onPress={() => change(dialog)}
                      >
                        {t(
                          dialog === "disable"
                            ? "VPN deaktivieren"
                            : "Profil löschen",
                        )}
                      </Button>
                    </div>
                  </>
                )}
              </div>
            </Inspect>
          )}
        </>
      )}
    </section>
  );
}
