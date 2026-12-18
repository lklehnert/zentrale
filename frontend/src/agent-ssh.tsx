import { Button } from "@heroui/react";
import { useEffect, useId, useState } from "react";

import { type API, useAPI } from "./api";
import { Icon } from "./icons";
import { useI18n } from "./preferences";
import { Failure, Inspect, Loading, useAction } from "./ui";

type SSHTarget = { address: string; hostKey: string; compatibility: boolean };
type SSHAccess = {
  publicKey: string;
  compatiblePublicKey?: string;
  targets: SSHTarget[];
  canEdit: boolean;
};

const emptyTarget: SSHTarget = {
  address: "",
  hostKey: "",
  compatibility: false,
};

async function loadSSHAccess(api: API, url: string, options?: RequestInit) {
  const response = await api.fetch(url, options);
  const result = await response.json();
  if (!response.ok) throw new Error(result.message);
  return result as SSHAccess;
}

export function AgentSSHDialog({
  agentId,
  onClose,
}: {
  agentId: string;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const action = useAction();
  const keyId = useId();
  const [access, setAccess] = useState<SSHAccess>();
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  const [draft, setDraft] = useState(emptyTarget);
  const [editing, setEditing] = useState(false);
  const url = `/agent-ssh/${encodeURIComponent(agentId)}`;
  const resetDraft = () => {
    setDraft(emptyTarget);
    setEditing(false);
  };

  useEffect(() => {
    const controller = new AbortController();
    void loadSSHAccess(api, url, { signal: controller.signal })
      .then((result) => {
        if (!controller.signal.aborted) setAccess(result);
      })
      .catch((failure: Error) => {
        if (!controller.signal.aborted) setError(failure.message);
      });
    return () => controller.abort();
  }, [api, url, attempt]);

  async function change(operation: string, target?: SSHTarget) {
    setAccess(
      await loadSSHAccess(api, url, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ action: operation, ...target }),
      }),
    );
    if (operation === "save" || target?.address === draft.address) resetDraft();
  }

  function keyRow(id: string, label: string, key: string) {
    return (
      <div className="space-y-1">
        <label htmlFor={id} className="block text-sm">
          {label}
        </label>
        <div className="mt-1 flex items-center gap-2">
          <input
            id={id}
            className="min-w-0 flex-1 rounded-lg border border-border bg-surface px-3 py-2 font-mono text-sm"
            value={key}
            readOnly
            onFocus={(event) => event.currentTarget.select()}
          />
          <Button
            variant="secondary"
            isIconOnly
            aria-label={t("Schlüssel kopieren") + " · " + label}
            onPress={() =>
              action.run(() => navigator.clipboard.writeText(key), "copy")
            }
          >
            <Icon name="copy" />
          </Button>
        </div>
      </div>
    );
  }

  return (
    <Inspect title={t("SSH-Zugriff des Agenten")} onClose={onClose}>
      {!access ? (
        error ? (
          <Failure
            message={error}
            onRetry={() => {
              setError("");
              setAttempt((value) => value + 1);
            }}
          />
        ) : (
          <Loading />
        )
      ) : (
        <div className="space-y-4">
          <p className="text-sm text-muted">
            {t(
              "Hinterlege den öffentlichen Schlüssel in authorized_keys des Zielkontos.",
            )}
          </p>
          {keyRow(
            keyId,
            t("Öffentlicher Schlüssel · ML-DSA-44 / Ed25519"),
            access.publicKey,
          )}
          {access.compatiblePublicKey ? (
            keyRow(
              keyId + "-compatible",
              t("Kompatibilitätsschlüssel · ECDSA P-521"),
              access.compatiblePublicKey,
            )
          ) : access.canEdit ? (
            <Button
              variant="ghost"
              isDisabled={action.busy}
              onPress={() => action.run(() => change("compatible"))}
            >
              {t("Kompatibilitätsschlüssel erstellen")}
            </Button>
          ) : null}
          <section
            aria-label={t("Freigegebene SSH-Ziele")}
            className="space-y-2 border-t border-border pt-3"
          >
            <h3 className="text-sm font-semibold">
              {t("Freigegebene SSH-Ziele")}
            </h3>
            {access.targets.length ? (
              <ul className="divide-y divide-border">
                {access.targets.map((target) => (
                  <li
                    key={target.address}
                    className="flex items-center justify-between gap-2 py-1"
                  >
                    <span className="min-w-0 break-all font-mono text-sm">
                      {target.address}
                    </span>
                    {access.canEdit && (
                      <div className="flex shrink-0 gap-1">
                        <Button
                          variant="ghost"
                          isDisabled={action.busy}
                          onPress={() => {
                            setDraft(target);
                            setEditing(true);
                          }}
                        >
                          {t("Bearbeiten")}
                        </Button>
                        <Button
                          variant="ghost"
                          isDisabled={action.busy}
                          onPress={() =>
                            action.run(() => change("remove", target))
                          }
                        >
                          {t("Entfernen")}
                        </Button>
                      </div>
                    )}
                  </li>
                ))}
              </ul>
            ) : (
              <p className="text-sm text-muted">
                {t("Keine SSH-Ziele freigegeben.")}
              </p>
            )}
          </section>
          {access.canEdit && (
            <form
              className="space-y-3"
              onSubmit={(event) => {
                event.preventDefault();
                void action.run(() => change("save", draft));
              }}
            >
              <label className="block space-y-1 text-sm">
                <span>{t("SSH-Ziel")}</span>
                <input
                  required
                  className="block w-full rounded-lg border border-border bg-surface px-3 py-2 font-mono"
                  placeholder="xy@z.machine.example"
                  value={draft.address}
                  readOnly={editing}
                  onChange={(event) =>
                    setDraft({ ...draft, address: event.target.value })
                  }
                />
              </label>
              <label className="block space-y-1 text-sm">
                <span>{t("Öffentlicher Hostschlüssel des Zielservers")}</span>
                <input
                  required
                  className="block w-full rounded-lg border border-border bg-surface px-3 py-2 font-mono"
                  placeholder="ssh-ed25519 AAAA…"
                  value={draft.hostKey}
                  onChange={(event) =>
                    setDraft({ ...draft, hostKey: event.target.value })
                  }
                />
              </label>
              {access.compatiblePublicKey && (
                <label className="flex items-center gap-2 text-sm">
                  <input
                    type="checkbox"
                    checked={draft.compatibility}
                    onChange={(event) =>
                      setDraft({
                        ...draft,
                        compatibility: event.target.checked,
                      })
                    }
                  />
                  {t("Kompatibilitätsschlüssel für dieses Ziel verwenden")}
                </label>
              )}
              <div className="flex gap-2">
                <Button type="submit" isDisabled={action.busy}>
                  {t("SSH-Ziel speichern")}
                </Button>
                {editing && (
                  <Button
                    variant="ghost"
                    onPress={resetDraft}
                    isDisabled={action.busy}
                  >
                    {t("Abbrechen")}
                  </Button>
                )}
              </div>
              <p className="text-sm text-muted">
                {t(
                  "Projektmitglieder mit Schreibzugriff können den Agenten auf freigegebenen Zielen arbeiten lassen.",
                )}
              </p>
            </form>
          )}
          <Failure message={action.error} />
        </div>
      )}
    </Inspect>
  );
}
