import { Button, Chip, Tabs } from "@heroui/react";
import { useEffect, useMemo, useState } from "react";
import { ActionsMenu } from "./actions-menu";
import { ResourceList, useResourcePage } from "./resource-page";
import { useBatch } from "./batches";
import { setRouteParameter, useRoute } from "./navigation";
import { useI18n } from "./preferences";
import { RustDialog } from "./rust-dialog";
import { loadRust } from "./rust";
import { Failure, Loading, Title } from "./ui";

type Key = {
  id: number | null;
  publicKey: string;
  fingerprint: string;
  name: string;
  badges: string[];
  usage: string;
  actions: [string, string, boolean][];
};
type Keyring = {
  key_query(generate: boolean): string;
  key_rows(data: string): string;
};

export function Keys({ personal = false }: { personal?: boolean }) {
  const [rust, ready] = useState<Keyring>();
  const [error, fail] = useState("");
  useEffect(() => {
    void loadRust()
      .then(ready)
      .catch((e) => fail(String(e)));
  }, []);
  if (error) return <Failure message={error} />;
  return rust ? <KeyPage rust={rust} personal={personal} /> : <Loading />;
}

function KeyPage({ rust, personal }: { rust: Keyring; personal: boolean }) {
  const { t, locale } = useI18n();
  const resource = useResourcePage(rust.key_query(false), { personal });
  const hosts = useRoute().params.get("type") === "hosts";
  const [edit, show] = useState<{ action: string; key?: Key }>();
  const { data, busy, mutate, run } = resource;
  const rows = useMemo(() => {
    const snapshot = JSON.stringify(data ?? {});
    return JSON.parse(rust.key_rows(snapshot)) as [Key[], Key[]];
  }, [rust, data, locale]);
  const own = useBatch(rows[0]);
  const trusted = useBatch(rows[1]);
  const generate = (compatibility: boolean) =>
    mutate(rust.key_query(true), { personal, compatibility });
  return (
    <>
      <Title
        description={t(
          "Eigene Schlüssel erlauben den Zugriff auf Maschinen und Repositories. Jeder Schlüssel hat einen eigenen Zweck.",
        )}
        action={
          hosts ? (
            <Button
              className="min-h-11"
              onPress={() => show({ action: "trust" })}
            >
              {t("Host-Schlüssel hinzufügen")}
            </Button>
          ) : (
            <>
              <Button
                className="min-h-11"
                variant="secondary"
                isDisabled={busy}
                onPress={() => generate(true)}
              >
                {t("ECDSA für ältere Server")}
              </Button>
              <Button
                className="min-h-11"
                isPending={busy}
                onPress={() => generate(false)}
              >
                {t("SSH-Schlüssel erzeugen")}
              </Button>
            </>
          )
        }
      >
        {t(personal ? "Persönliche SSH-Schlüssel" : "Schlüssel")}
      </Title>
      <Failure message={resource.error} onRetry={resource.retry} />
      <Tabs
        variant="secondary"
        align="start"
        className="gap-5"
        selectedKey={hosts ? "hosts" : "private"}
        onSelectionChange={(key) => setRouteParameter("type", String(key))}
      >
        <Tabs.ListContainer>
          <Tabs.List aria-label={t("Schlüsselart")}>
            {(["private", "hosts"] as const).map((id) => (
              <Tabs.Tab key={id} id={id} className="min-h-11 w-auto shrink-0">
                {t(
                  id === "private"
                    ? "Eigene Schlüssel"
                    : "Vertrauenswürdige Hosts",
                )}
                <Tabs.Indicator />
              </Tabs.Tab>
            ))}
          </Tabs.List>
        </Tabs.ListContainer>
        <Tabs.Panel
          key={hosts ? "hosts" : "private"}
          id={hosts ? "hosts" : "private"}
          className="p-0"
        >
          <p className="mb-5 max-w-2xl text-sm leading-6 text-muted">
            {hosts
              ? t(
                  "Host-Schlüssel werden beim ersten Verbindungsaufbau geprüft. Hier lassen sich vorhandene Vertrauensbeziehungen einsehen und entziehen.",
                )
              : t(
                  "Maschinenschlüssel gehören in ~/.ssh/authorized_keys. Repo-Schlüssel werden automatisch als Deploy-Keys hinterlegt. Private Schlüssel bleiben in der Zentrale.",
                ) +
                " " +
                t(
                  "Der Standardschlüssel verwendet ML-DSA-44 + Ed25519 und benötigt OpenSSH 10.6 oder einen kompatiblen SSH-Server.",
                )}
          </p>
          <ResourceList
            resource={resource}
            batch={hosts ? trusted : own}
            empty={t(
              hosts
                ? "Noch keine vertrauenswürdigen Hosts"
                : "Keine SSH-Schlüssel",
            )}
            className="divide-y divide-separator"
          >
            {(key) => (
              <section
                key={key.id ?? key.fingerprint}
                className="flex min-w-0 flex-wrap items-center gap-3 py-4"
              >
                <div className="min-w-0 flex-1 basis-64 space-y-2">
                  <div className="flex flex-wrap items-center gap-3">
                    <h2 className="min-w-0 break-all text-base font-medium">
                      {key.name}
                    </h2>
                    {key.badges.map((b) => (
                      <Chip key={b} size="sm" variant="soft">
                        {b}
                      </Chip>
                    ))}
                  </div>
                  <p className="break-all font-mono text-xs text-muted">
                    {key.fingerprint}
                  </p>
                  {key.usage && (
                    <p className="text-xs text-muted">{key.usage}</p>
                  )}
                </div>
                <div className="flex items-center gap-1">
                  <Button
                    className="min-h-11"
                    aria-label={t("Öffentlichen Schlüssel kopieren")}
                    size="sm"
                    variant="secondary"
                    onPress={() =>
                      run(() => navigator.clipboard.writeText(key.publicKey))
                    }
                  >
                    {t("Kopieren")}
                  </Button>
                  <ActionsMenu
                    label={t("Aktionen für {name}", {
                      name: hosts ? key.fingerprint : key.name,
                    })}
                    isDisabled={busy}
                    actions={key.actions.map(([id, label, enabled]) => ({
                      id,
                      label,
                      isDisabled: !enabled,
                      destructive: id !== "rename",
                      onAction: () => show({ action: id, key }),
                    }))}
                  />
                </div>
              </section>
            )}
          </ResourceList>
        </Tabs.Panel>
      </Tabs>
      {edit && (
        <RustDialog
          mode="key"
          value={{ ...edit, personal }}
          onClose={() => show(undefined)}
        />
      )}
    </>
  );
}
